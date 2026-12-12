pub mod http;
pub mod input;
pub mod pairing;
pub mod spa_pod;
pub mod webrtc;

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};

use http::HttpServer;
use pairing::PairingState;
use webrtc::{AudioPacket, VideoFrame, WebRtcSession};

pub use pairing::generate_qr_matrix;

#[derive(Debug, Clone)]
pub struct WirelessConfig {
    pub port: u16,
    pub audio_enabled: bool,
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClientResolution {
    pub width: u32,
    pub height: u32,
    pub dpr: f32,
}

impl ClientResolution {
    /// Align width to 16-pixel boundaries (required by Android GPU/MediaCodec YUV decoders) and
    /// height to 8-pixel boundaries (preserving standard 720p/1080p/1440p/4K), clamped to safe bounds.
    pub fn sanitized(width: u32, height: u32, dpr: f32) -> Self {
        let align = |n: u32, step: u32, min: u32, max: u32| -> u32 {
            let clamped = n.clamp(min, max);
            ((clamped + step / 2) / step * step).clamp(min, max)
        };
        Self {
            width: align(width, 16, 320, 3840),
            height: align(height, 8, 240, 2160),
            dpr: if dpr.is_finite() {
                dpr.clamp(1.0, 3.0)
            } else {
                1.0
            },
        }
    }

    pub fn density_dpi(&self) -> i32 {
        (self.dpr * 160.0).round() as i32
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RemoteInputEvent {
    PointerMoveAbs { x_norm: f64, y_norm: f64, buttons: i32 },
    PointerMoveRel { dx: f64, dy: f64, buttons: i32 },
    PointerWheel { scroll_x: f64, scroll_y: f64 },
    Key { scancode: u32, pressed: bool },
    ReleaseAll,
}

#[derive(Debug, Clone)]
pub struct WirelessStatus {
    pub running: bool,
    pub port: u16,
    pub pin: String,
    pub qr_token: String,
    pub connected: bool,
    pub width: u32,
    pub height: u32,
    pub audio_active: bool,
}

pub trait WirelessCallbacks: Send + Sync + 'static {
    fn local_ips(&self) -> Vec<Ipv4Addr>;
    fn on_client_connected(&self, res: ClientResolution, audio: bool);
    fn on_client_resized(&self, res: ClientResolution);
    fn on_client_disconnected(&self);
    fn on_request_keyframe(&self);
    fn on_input(&self, event: RemoteInputEvent);
    fn on_status_changed(&self, status: WirelessStatus);
}

#[derive(Default)]
struct ConnectionSnapshot {
    connected: bool,
    width: u32,
    height: u32,
    audio_active: bool,
}

pub(crate) struct WirelessInner {
    pub config: WirelessConfig,
    pub pairing: Mutex<PairingState>,
    callbacks: Arc<dyn WirelessCallbacks>,
    active_session: Mutex<Option<Arc<WebRtcSession>>>,
    snapshot: Mutex<ConnectionSnapshot>,
    actual_port: Mutex<u16>,
}

/// Wrapper callbacks that keep `WirelessInner`'s connection snapshot in sync before forwarding.
struct TrackedCallbacks {
    inner: std::sync::Weak<WirelessInner>,
    outer: Arc<dyn WirelessCallbacks>,
}

impl WirelessCallbacks for TrackedCallbacks {
    fn local_ips(&self) -> Vec<Ipv4Addr> {
        self.outer.local_ips()
    }

    fn on_client_connected(&self, res: ClientResolution, audio: bool) {
        if let Some(inner) = self.inner.upgrade() {
            {
                let mut snap = inner.snapshot.lock().unwrap();
                snap.connected = true;
                snap.width = res.width;
                snap.height = res.height;
                snap.audio_active = audio;
            }
            self.outer.on_client_connected(res, audio);
            self.outer.on_status_changed(inner.status());
        }
    }

    fn on_client_resized(&self, res: ClientResolution) {
        if let Some(inner) = self.inner.upgrade() {
            {
                let mut snap = inner.snapshot.lock().unwrap();
                snap.width = res.width;
                snap.height = res.height;
            }
            self.outer.on_client_resized(res);
            self.outer.on_status_changed(inner.status());
        }
    }

    fn on_client_disconnected(&self) {
        if let Some(inner) = self.inner.upgrade() {
            {
                let mut snap = inner.snapshot.lock().unwrap();
                snap.connected = false;
                snap.audio_active = false;
            }
            self.outer.on_client_disconnected();
            self.outer.on_status_changed(inner.status());
        }
    }

    fn on_request_keyframe(&self) {
        self.outer.on_request_keyframe();
    }

    fn on_input(&self, event: RemoteInputEvent) {
        self.outer.on_input(event);
    }

    fn on_status_changed(&self, status: WirelessStatus) {
        self.outer.on_status_changed(status);
    }
}

impl WirelessInner {
    pub fn status(&self) -> WirelessStatus {
        let pairing = self.pairing.lock().unwrap();
        let snap = self.snapshot.lock().unwrap();
        let port = *self.actual_port.lock().unwrap();
        WirelessStatus {
            running: true,
            port,
            pin: pairing.formatted_pin(),
            qr_token: pairing.qr_token().to_string(),
            connected: snap.connected,
            width: snap.width,
            height: snap.height,
            audio_active: snap.audio_active,
        }
    }

    pub fn accept_offer(
        self: &Arc<Self>,
        offer_sdp: &str,
        res: ClientResolution,
        audio_requested: bool,
    ) -> Result<String, String> {
        // Stop any previous client cleanly before accepting the new one.
        self.disconnect_active_session();

        let ips = self.callbacks.local_ips();
        let tracked: Arc<dyn WirelessCallbacks> = Arc::new(TrackedCallbacks {
            inner: Arc::downgrade(self),
            outer: Arc::clone(&self.callbacks),
        });

        let (session, answer_sdp) =
            WebRtcSession::start(offer_sdp, ips, res, audio_requested, tracked)?;
        *self.active_session.lock().unwrap() = Some(session);
        Ok(answer_sdp)
    }

    pub fn disconnect_active_session(&self) {
        let old = self.active_session.lock().unwrap().take();
        if let Some(session) = old {
            session.stop();
        }
    }
}

/// Top-level wireless display server combining HTTP pairing/signaling and WebRTC media/input.
pub struct WirelessServer {
    inner: Arc<WirelessInner>,
    http: HttpServer,
}

impl WirelessServer {
    pub fn start(
        config: WirelessConfig,
        callbacks: Arc<dyn WirelessCallbacks>,
    ) -> Result<Arc<Self>, String> {
        let requested_port = config.port;
        let inner = Arc::new(WirelessInner {
            config,
            pairing: Mutex::new(PairingState::new()),
            callbacks: Arc::clone(&callbacks),
            active_session: Mutex::new(None),
            snapshot: Mutex::new(ConnectionSnapshot::default()),
            actual_port: Mutex::new(requested_port),
        });

        let http = HttpServer::start(requested_port, Arc::clone(&inner))?;
        *inner.actual_port.lock().unwrap() = http.port();

        let server = Arc::new(Self { inner, http });
        callbacks.on_status_changed(server.status());
        Ok(server)
    }

    pub fn port(&self) -> u16 {
        self.http.port()
    }

    pub fn status(&self) -> WirelessStatus {
        self.inner.status()
    }

    pub fn regenerate_pin(&self) -> (String, String) {
        self.inner.disconnect_active_session();
        let pair = self.inner.pairing.lock().unwrap().regenerate();
        self.inner.callbacks.on_status_changed(self.status());
        pair
    }

    pub fn push_video_frame(&self, data: Vec<u8>, pts_us: u64, keyframe: bool) {
        if let Some(session) = self.inner.active_session.lock().unwrap().as_ref() {
            session.push_video_frame(VideoFrame {
                data,
                pts_us,
                keyframe,
            });
        }
    }

    pub fn push_audio_packet(&self, data: Vec<u8>, pts_us: u64) {
        if let Some(session) = self.inner.active_session.lock().unwrap().as_ref() {
            session.push_audio_packet(AudioPacket { data, pts_us });
        }
    }

    pub fn notify_actual_resolution(&self, width: u32, height: u32) {
        {
            let mut snap = self.inner.snapshot.lock().unwrap();
            snap.width = width;
            snap.height = height;
        }
        if let Some(session) = self.inner.active_session.lock().unwrap().as_ref() {
            session.send_control(format!(r#"{{"t":"res","w":{width},"h":{height}}}"#));
        }
        self.inner.callbacks.on_status_changed(self.status());
    }

    pub fn disconnect_client(&self) {
        self.inner.disconnect_active_session();
    }

    pub fn stop(&self) {
        self.http.stop();
        self.inner.disconnect_active_session();
        let mut status = self.status();
        status.running = false;
        status.connected = false;
        status.audio_active = false;
        self.inner.callbacks.on_status_changed(status);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpStream, UdpSocket};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    use str0m::change::SdpAnswer;
    use str0m::media::{Direction, MediaKind};
    use str0m::net::{Protocol, Receive};
    use str0m::{Candidate, Event, Input, Output, Rtc};

    struct TestCallbacks {
        connected: AtomicBool,
        disconnected: AtomicBool,
        keyframes: AtomicUsize,
        inputs: Mutex<Vec<RemoteInputEvent>>,
        resizes: Mutex<Vec<ClientResolution>>,
    }

    impl TestCallbacks {
        fn new() -> Self {
            Self {
                connected: AtomicBool::new(false),
                disconnected: AtomicBool::new(false),
                keyframes: AtomicUsize::new(0),
                inputs: Mutex::new(Vec::new()),
                resizes: Mutex::new(Vec::new()),
            }
        }
    }

    impl WirelessCallbacks for TestCallbacks {
        fn local_ips(&self) -> Vec<Ipv4Addr> {
            vec![Ipv4Addr::LOCALHOST]
        }
        fn on_client_connected(&self, _res: ClientResolution, _audio: bool) {
            self.connected.store(true, Ordering::SeqCst);
        }
        fn on_client_resized(&self, res: ClientResolution) {
            self.resizes.lock().unwrap().push(res);
        }
        fn on_client_disconnected(&self) {
            self.disconnected.store(true, Ordering::SeqCst);
        }
        fn on_request_keyframe(&self) {
            self.keyframes.fetch_add(1, Ordering::SeqCst);
        }
        fn on_input(&self, event: RemoteInputEvent) {
            self.inputs.lock().unwrap().push(event);
        }
        fn on_status_changed(&self, _status: WirelessStatus) {}
    }

    fn http_request(
        port: u16,
        method: &str,
        path: &str,
        auth: Option<&str>,
        body: Option<&str>,
    ) -> (u16, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let body_bytes = body.unwrap_or("").as_bytes();
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n",
            body_bytes.len()
        );
        if let Some(tok) = auth {
            req.push_str(&format!("Authorization: Bearer {tok}\r\n"));
        }
        req.push_str("\r\n");
        stream.write_all(req.as_bytes()).unwrap();
        stream.write_all(body_bytes).unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        let status_code = resp
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u16>()
            .unwrap();
        let resp_body = resp.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
        (status_code, resp_body)
    }

    #[test]
    fn full_http_pairing_and_webrtc_media_and_input_roundtrip() {
        let cb = Arc::new(TestCallbacks::new());
        let server = WirelessServer::start(
            WirelessConfig {
                port: 0,
                audio_enabled: true,
                version: "test".into(),
            },
            cb.clone(),
        )
        .unwrap();
        let port = server.port();
        let status = server.status();

        // 1. Viewer HTML is served at GET /
        let (code, html) = http_request(port, "GET", "/", None, None);
        assert_eq!(code, 200);
        assert!(html.contains("Local Desktop"));

        // 2. Unauthenticated /api/offer is rejected
        let (code, _) = http_request(port, "POST", "/api/offer", None, Some(r#"{"sdp":""}"#));
        assert_eq!(code, 401);

        // 3. Pair with PIN
        let pair_body = serde_json::json!({ "pin": status.pin }).to_string();
        let (code, resp) = http_request(port, "POST", "/api/pair", None, Some(&pair_body));
        assert_eq!(code, 200);
        let parsed: serde_json::Value = serde_json::from_str(&resp).unwrap();
        let session_token = parsed["session"].as_str().unwrap().to_string();

        // 4. Create a simulated browser Rtc peer (Offerer: recvonly video + audio + DataChannel)
        webrtc::ensure_crypto_provider();
        let client_sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        let client_addr = client_sock.local_addr().unwrap();
        let mut client = Rtc::builder()
            .clear_codecs()
            .enable_h264(true)
            .enable_opus(true, false)
            .build(Instant::now());
        client.add_local_candidate(Candidate::host(client_addr, "udp").unwrap());

        let mut api = client.sdp_api();
        let _v_mid = api.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
        let _a_mid = api.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None);
        let client_cid = api.add_channel("input".into());
        let (offer, pending) = api.apply().unwrap();

        let offer_body = serde_json::json!({
            "sdp": offer.to_sdp_string(),
            "width": 1280,
            "height": 720,
            "dpr": 1.0,
            "audio": true
        })
        .to_string();
        let (code, ans_resp) = http_request(
            port,
            "POST",
            "/api/offer",
            Some(&session_token),
            Some(&offer_body),
        );
        assert_eq!(code, 200, "offer response: {ans_resp}");
        let ans_json: serde_json::Value = serde_json::from_str(&ans_resp).unwrap();
        let answer = SdpAnswer::from_sdp_string(ans_json["sdp"].as_str().unwrap()).unwrap();
        client.sdp_api().accept_answer(pending, answer).unwrap();

        // 5. Pump client UDP loop until DataChannel opens, send input + resize, receive video + audio!
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut channel_opened = false;
        let mut sent_inputs = false;
        let mut got_pong = false;
        let mut got_video = false;
        let mut got_audio = false;
        let mut buf = vec![0u8; 65536];

        while Instant::now() < deadline && !(got_pong && got_video && got_audio) {
            if channel_opened && !sent_inputs {
                sent_inputs = true;
                if let Some(mut ch) = client.channel(client_cid) {
                    let _ = ch.write(false, br#"{"t":"m","x":0.5,"y":0.5,"b":1}"#);
                    let _ = ch.write(false, br#"{"t":"k","c":"KeyA","d":true}"#);
                    let _ = ch.write(false, br#"{"t":"r","w":1920,"h":1080,"dpr":1.5}"#);
                    let _ = ch.write(false, br#"{"t":"ping","ts":42.5}"#);
                }
                // Push a synthetic Annex-B H.264 IDR frame (SPS+PPS+IDR) and a dummy Opus frame
                let h264_idr = vec![
                    0, 0, 0, 1, 0x67, 0x42, 0xe0, 0x1f, // SPS
                    0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80, // PPS
                    0, 0, 0, 1, 0x65, 0x88, 0x84, 0x00, 0x11, 0x22, // IDR
                ];
                server.push_video_frame(h264_idr, 1000, true);
                server.push_audio_packet(vec![0xf8, 0xff, 0xfe, 0x01, 0x02], 1000);
            }

            let timeout = loop {
                match client.poll_output().unwrap() {
                    Output::Timeout(t) => break t,
                    Output::Transmit(tx) => {
                        let _ = client_sock.send_to(&tx.contents, tx.destination);
                    }
                    Output::Event(ev) => match ev {
                        Event::ChannelOpen(_, _) => {
                            channel_opened = true;
                        }
                        Event::ChannelData(data) => {
                            if let Ok(s) = std::str::from_utf8(&data.data) {
                                if s.contains("pong") {
                                    got_pong = true;
                                }
                            }
                        }
                        Event::MediaData(md) => {
                            if md.params.spec().codec == str0m::format::Codec::H264 {
                                got_video = true;
                            } else if md.params.spec().codec == str0m::format::Codec::Opus {
                                got_audio = true;
                            }
                        }
                        _ => {}
                    },
                }
            };

            let wait = timeout
                .saturating_duration_since(Instant::now())
                .clamp(Duration::from_millis(1), Duration::from_millis(20));
            let _ = client_sock.set_read_timeout(Some(wait));
            match client_sock.recv_from(&mut buf) {
                Ok((n, src)) => {
                    let rx = Receive::new(Protocol::Udp, src, client_addr, &buf[..n]).unwrap();
                    let _ = client.handle_input(Input::Receive(Instant::now(), rx));
                }
                Err(_) => {
                    let _ = client.handle_input(Input::Timeout(Instant::now()));
                }
            }
        }

        assert!(cb.connected.load(Ordering::SeqCst), "server should detect ICE connect");
        assert!(got_pong, "client should receive pong over DataChannel");
        assert!(got_video, "client should receive encrypted H.264 SRTP video frame");
        assert!(got_audio, "client should receive encrypted Opus SRTP audio packet");
        assert!(cb.keyframes.load(Ordering::SeqCst) >= 1, "server should request initial keyframe");

        let inputs = cb.inputs.lock().unwrap();
        assert!(inputs.iter().any(|e| matches!(e, RemoteInputEvent::PointerMoveAbs { .. })));
        assert!(inputs.iter().any(|e| matches!(e, RemoteInputEvent::Key { scancode: 30, pressed: true })));
        drop(inputs);

        let resizes = cb.resizes.lock().unwrap();
        assert_eq!(resizes.as_slice(), &[ClientResolution { width: 1920, height: 1080, dpr: 1.5 }]);
        drop(resizes);

        server.stop();
        assert!(cb.disconnected.load(Ordering::SeqCst));
    }
}
