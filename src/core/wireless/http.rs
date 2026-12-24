use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};

use super::pairing::PairError;
use super::{ClientResolution, WirelessInner};

const VIEWER_HTML: &str = include_str!("../../../assets/wireless-display.html");
const MAX_REQUEST_BYTES: u64 = 128 * 1024;
const SOCKET_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_CONNECTIONS: usize = 32;

#[derive(Deserialize)]
struct PairRequest {
    pin: String,
}

#[derive(Deserialize)]
struct OfferRequest {
    sdp: String,
    width: u32,
    height: u32,
    dpr: f32,
}

pub struct HttpServer {
    port: u16,
    stop: Arc<AtomicBool>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl HttpServer {
    pub(crate) fn start(
        listener: TcpListener,
        port: u16,
        inner: Arc<WirelessInner>,
    ) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let join = thread::Builder::new()
            .name("wireless-http".into())
            .spawn(move || {
                log::info!("Wireless display HTTP server listening on port {port}");
                for stream in listener.incoming() {
                    if stop_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    match stream {
                        // Each connection holds on to it.
                        Ok(_) if Arc::strong_count(&inner) > MAX_CONNECTIONS => {
                            log::debug!("Too many HTTP connections");
                        }
                        Ok(stream) => {
                            let inner = Arc::clone(&inner);
                            let _ = thread::Builder::new()
                                .name("wireless-http-conn".into())
                                .spawn(move || handle_connection(&stream, &inner));
                        }
                        Err(err) => log::debug!("HTTP accept error: {err}"),
                    }
                }
                log::info!("Wireless display HTTP server stopped");
            })?;

        Ok(Self {
            port,
            stop,
            join: Mutex::new(Some(join)),
        })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        // Poke the blocking accept() call so the listener thread exits promptly.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(handle) = self.join.lock().unwrap().take() {
            let _ = handle.join();
        }
    }
}

struct ParsedRequest {
    method: String,
    path: String,
    auth_bearer: Option<String>,
    body: Vec<u8>,
}

/// `None` closes the connection: the browser opened it in advance and never used it, or sent
/// something that isn't a request.
fn read_request(stream: &TcpStream) -> Option<ParsedRequest> {
    let mut reader = BufReader::new(stream.take(MAX_REQUEST_BYTES));
    let mut request_line = String::new();
    reader.read_line(&mut request_line).ok()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();

    let mut content_length = 0;
    let mut auth_bearer = None;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let Some((name, value)) = line.split_once(':') else {
            break;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            content_length = value.parse().ok()?;
        } else if name.eq_ignore_ascii_case("authorization") {
            auth_bearer = value.strip_prefix("Bearer ").map(str::to_string);
        }
    }
    let mut body = Vec::new();
    reader.take(content_length).read_to_end(&mut body).ok()?;

    Some(ParsedRequest {
        method,
        path,
        auth_bearer,
        body,
    })
}

fn handle_connection(stream: &TcpStream, inner: &Arc<WirelessInner>) {
    let _ = stream.set_read_timeout(Some(SOCKET_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SOCKET_TIMEOUT));
    let (Some(request), Ok(local), Ok(peer)) = (
        read_request(stream),
        stream.local_addr(),
        stream.peer_addr(),
    ) else {
        return;
    };
    let result = if request.method == "GET" && request.path == "/" {
        write_response(stream, "200 OK", "text/html", VIEWER_HTML)
    } else {
        let (status, json) = answer(&request, local.ip(), peer.ip(), inner);
        write_response(stream, status, "application/json", &json.to_string())
    };
    if let Err(err) = result {
        log::debug!("HTTP write error: {err}");
    }
}

/// The status and the JSON for a request to the API.
fn answer(
    request: &ParsedRequest,
    local_ip: IpAddr,
    peer_ip: IpAddr,
    inner: &Arc<WirelessInner>,
) -> (&'static str, Value) {
    let error = |status, message: &str| (status, json!({ "error": message }));
    let is_paired = || {
        let session = request.auth_bearer.as_deref().unwrap_or_default();
        inner.pairing.lock().unwrap().verify_session(session)
    };
    match (request.method.as_str(), request.path.as_str()) {
        ("POST", "/api/pair") => {
            let Ok(PairRequest { pin }) = serde_json::from_slice(&request.body) else {
                return error("400 Bad Request", "Invalid pairing request");
            };
            let mut pairing = inner.pairing.lock().unwrap();
            let paired = pairing.pair(&pin, peer_ip, Instant::now());
            match paired {
                Ok(session) => ("200 OK", json!({ "session": session })),
                Err(PairError::WrongPin) => error("401 Unauthorized", "Wrong PIN"),
                Err(PairError::RateLimited) => error(
                    "429 Too Many Requests",
                    "Too many wrong PINs, try again in 30 seconds",
                ),
            }
        }
        ("POST", "/api/offer" | "/api/disconnect") if !is_paired() => {
            error("401 Unauthorized", "Not paired")
        }
        ("POST", "/api/offer") => {
            let Ok(offer) = serde_json::from_slice::<OfferRequest>(&request.body) else {
                return error("400 Bad Request", "Invalid offer");
            };
            let res = ClientResolution::sanitized(offer.width, offer.height, offer.dpr);
            match inner.accept_offer(&offer.sdp, local_ip, res) {
                Ok(sdp) => (
                    "200 OK",
                    json!({ "sdp": sdp, "audio": inner.audio_enabled }),
                ),
                Err(err) => {
                    log::warn!("WebRTC offer rejected: {err}");
                    error("500 Internal Server Error", &err.to_string())
                }
            }
        }
        ("POST", "/api/disconnect") => {
            inner.disconnect_active_session();
            ("200 OK", json!({}))
        }
        _ => error("404 Not Found", "Not found"),
    }
}

fn write_response(
    mut stream: &TcpStream,
    status: &str,
    content_type: &str,
    body: &str,
) -> io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: {content_type}; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body.as_bytes())
}
