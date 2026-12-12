use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::json;

use super::pairing::PairError;
use super::{ClientResolution, WirelessInner};

const VIEWER_HTML: &str = include_str!("../../../assets/wireless-display.html");
const MAX_BODY_BYTES: usize = 128 * 1024;
const SOCKET_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Deserialize)]
struct PairRequest {
    pin: Option<String>,
    token: Option<String>,
}

#[derive(Deserialize)]
struct OfferRequest {
    sdp: String,
    #[serde(default = "default_width")]
    width: u32,
    #[serde(default = "default_height")]
    height: u32,
    #[serde(default = "default_dpr")]
    dpr: f32,
    #[serde(default = "default_true")]
    audio: bool,
}

fn default_width() -> u32 {
    1920
}
fn default_height() -> u32 {
    1080
}
fn default_dpr() -> f32 {
    1.0
}
fn default_true() -> bool {
    true
}

pub struct HttpServer {
    bound_addr: SocketAddr,
    stop: Arc<AtomicBool>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl HttpServer {
    pub(crate) fn start(port: u16, inner: Arc<WirelessInner>) -> Result<Self, String> {
        let listener = TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port)))
            .map_err(|e| format!("Failed to bind HTTP server on port {port}: {e}"))?;
        let bound_addr = listener
            .local_addr()
            .map_err(|e| format!("Failed to query HTTP server address: {e}"))?;
        listener
            .set_nonblocking(false)
            .map_err(|e| format!("Failed to configure HTTP listener: {e}"))?;

        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let join = thread::Builder::new()
            .name("wireless-http".into())
            .spawn(move || {
                log::info!("Wireless display HTTP server listening on {bound_addr}");
                for stream in listener.incoming() {
                    if stop_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    match stream {
                        Ok(stream) => {
                            let inner = Arc::clone(&inner);
                            let _ = thread::Builder::new()
                                .name("wireless-http-conn".into())
                                .spawn(move || handle_connection(stream, &inner));
                        }
                        Err(err) => {
                            if stop_flag.load(Ordering::Relaxed) {
                                break;
                            }
                            log::debug!("HTTP accept error: {err}");
                        }
                    }
                }
                log::info!("Wireless display HTTP server stopped");
            })
            .map_err(|e| format!("Failed to spawn HTTP server thread: {e}"))?;

        Ok(Self {
            bound_addr,
            stop,
            join: Mutex::new(Some(join)),
        })
    }

    pub fn port(&self) -> u16 {
        self.bound_addr.port()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        // Poke the blocking accept() call so the listener thread exits promptly.
        let _ = TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], self.bound_addr.port())),
            Duration::from_millis(200),
        );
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

enum ReadOutcome {
    Request(ParsedRequest),
    /// Peer closed or idled out before sending a request line (e.g. browser speculative preconnect).
    IdleOrClosed,
    Malformed,
}

fn read_request(stream: &mut TcpStream) -> ReadOutcome {
    let Ok(cloned) = stream.try_clone() else {
        return ReadOutcome::IdleOrClosed;
    };
    let mut reader = BufReader::new(cloned);
    let mut request_line = String::new();
    // Skip any leading empty CRLFs per RFC 9112 §2.2; treat EOF/timeout before any request line
    // as a benign idle/speculative preconnect socket and close silently.
    loop {
        request_line.clear();
        match reader.read_line(&mut request_line) {
            Ok(0) => return ReadOutcome::IdleOrClosed,
            Ok(_) => {
                if !request_line.trim().is_empty() {
                    break;
                }
            }
            Err(err)
                if err.kind() == std::io::ErrorKind::WouldBlock
                    || err.kind() == std::io::ErrorKind::TimedOut
                    || err.kind() == std::io::ErrorKind::ConnectionReset
                    || err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                return ReadOutcome::IdleOrClosed;
            }
            Err(_) => return ReadOutcome::Malformed,
        }
    }
    let mut parts = request_line.split_whitespace();
    let Some(method) = parts.next().map(str::to_string) else {
        return ReadOutcome::Malformed;
    };
    let Some(raw_target) = parts.next() else {
        return ReadOutcome::Malformed;
    };
    let path = raw_target.split('?').next().unwrap_or(raw_target).to_string();

    let mut content_length = 0usize;
    let mut auth_bearer = None;
    let mut header_count = 0usize;

    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => return ReadOutcome::Malformed,
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > 64 {
            return ReadOutcome::Malformed;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            let name_lower = name.trim().to_ascii_lowercase();
            let val = value.trim();
            if name_lower == "content-length" {
                let Ok(len) = val.parse::<usize>() else {
                    return ReadOutcome::Malformed;
                };
                content_length = len;
            } else if name_lower == "authorization" {
                if let Some(token) = val.strip_prefix("Bearer ").or_else(|| val.strip_prefix("bearer ")) {
                    auth_bearer = Some(token.trim().to_string());
                }
            }
        }
    }

    if content_length > MAX_BODY_BYTES {
        return ReadOutcome::Malformed;
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 && reader.read_exact(&mut body).is_err() {
        return ReadOutcome::Malformed;
    }

    ReadOutcome::Request(ParsedRequest {
        method,
        path,
        auth_bearer,
        body,
    })
}

fn handle_connection(mut stream: TcpStream, inner: &Arc<WirelessInner>) {
    let _ = stream.set_read_timeout(Some(SOCKET_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SOCKET_TIMEOUT));

    let req = match read_request(&mut stream) {
        ReadOutcome::Request(req) => req,
        ReadOutcome::IdleOrClosed => return,
        ReadOutcome::Malformed => {
            let _ = write_json(&mut stream, 400, "Bad Request", &json!({ "error": "Malformed HTTP request" }));
            return;
        }
    };

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => {
            let _ = write_response(
                &mut stream,
                200,
                "OK",
                "text/html; charset=utf-8",
                VIEWER_HTML.as_bytes(),
            );
        }
        ("HEAD", "/") | ("HEAD", "/index.html") => {
            let _ = write_head_response(
                &mut stream,
                200,
                "OK",
                "text/html; charset=utf-8",
                VIEWER_HTML.len(),
            );
        }
        ("GET", "/api/info") => {
            let status = inner.status();
            let _ = write_json(
                &mut stream,
                200,
                "OK",
                &json!({
                    "name": "Local Desktop",
                    "version": inner.config.version,
                    "audio": inner.config.audio_enabled,
                    "connected": status.connected,
                }),
            );
        }
        ("POST", "/api/pair") => {
            let parsed: PairRequest = match serde_json::from_slice(&req.body) {
                Ok(p) => p,
                Err(_) => {
                    let _ = write_json(&mut stream, 400, "Bad Request", &json!({ "error": "Invalid JSON body" }));
                    return;
                }
            };
            let now = Instant::now();
            let result = {
                let mut pairing = inner.pairing.lock().unwrap();
                if let Some(token) = parsed.token.as_deref() {
                    pairing.pair_with_token(token, now)
                } else if let Some(pin) = parsed.pin.as_deref() {
                    pairing.pair_with_pin(pin, now)
                } else {
                    Err(PairError::InvalidCredentials)
                }
            };
            match result {
                Ok(session) => {
                    let _ = write_json(
                        &mut stream,
                        200,
                        "OK",
                        &json!({
                            "session": session,
                            "audio": inner.config.audio_enabled,
                        }),
                    );
                }
                Err(PairError::InvalidCredentials) => {
                    let _ = write_json(
                        &mut stream,
                        401,
                        "Unauthorized",
                        &json!({ "error": "Invalid pairing PIN or QR token." }),
                    );
                }
                Err(PairError::RateLimited) => {
                    let _ = write_json(
                        &mut stream,
                        429,
                        "Too Many Requests",
                        &json!({ "error": "Too many failed attempts. Wait 30 seconds and try again." }),
                    );
                }
            }
        }
        ("POST", "/api/offer") => {
            if !is_authorized(&req, inner) {
                let _ = write_json(
                    &mut stream,
                    401,
                    "Unauthorized",
                    &json!({ "error": "Authentication required" }),
                );
                return;
            }
            let offer: OfferRequest = match serde_json::from_slice(&req.body) {
                Ok(o) => o,
                Err(_) => {
                    let _ = write_json(
                        &mut stream,
                        400,
                        "Bad Request",
                        &json!({ "error": "Invalid SDP offer payload" }),
                    );
                    return;
                }
            };
            let res = ClientResolution::sanitized(offer.width, offer.height, offer.dpr);
            let want_audio = offer.audio && inner.config.audio_enabled;
            match inner.accept_offer(&offer.sdp, res, want_audio) {
                Ok(answer_sdp) => {
                    let _ = write_json(
                        &mut stream,
                        200,
                        "OK",
                        &json!({
                            "sdp": answer_sdp,
                            "width": res.width,
                            "height": res.height,
                        }),
                    );
                }
                Err(err) => {
                    log::warn!("WebRTC offer rejected: {err}");
                    let _ = write_json(
                        &mut stream,
                        500,
                        "Internal Server Error",
                        &json!({ "error": err }),
                    );
                }
            }
        }
        ("POST", "/api/disconnect") => {
            if !is_authorized(&req, inner) {
                let _ = write_json(
                    &mut stream,
                    401,
                    "Unauthorized",
                    &json!({ "error": "Authentication required" }),
                );
                return;
            }
            inner.disconnect_active_session();
            let _ = write_json(&mut stream, 200, "OK", &json!({ "ok": true }));
        }
        _ => {
            let _ = write_json(&mut stream, 404, "Not Found", &json!({ "error": "Not found" }));
        }
    }
}

fn is_authorized(req: &ParsedRequest, inner: &WirelessInner) -> bool {
    let Some(token) = req.auth_bearer.as_deref() else {
        return false;
    };
    inner.pairing.lock().unwrap().verify_session(token)
}

fn write_json(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    value: &serde_json::Value,
) -> std::io::Result<()> {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
    write_response(stream, code, reason, "application/json; charset=utf-8", &body)
}

fn write_head_response(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    content_type: &str,
    content_length: usize,
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {code} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {content_length}\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Connection: close\r\n\r\n"
    );
    stream.write_all(header.as_bytes())?;
    stream.flush()
}

fn write_response(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {code} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}
