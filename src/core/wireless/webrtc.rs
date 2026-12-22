use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use str0m::change::SdpOffer;
use str0m::channel::ChannelId;
use str0m::format::Codec;
use str0m::media::{Frequency, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};

use super::input::{parse_client_message, ClientMessage};
use super::{ClientResolution, RemoteInputEvent, WirelessCallbacks};

/// Maximum queued video frames before dropping older non-keyframes to preserve low latency.
const MAX_VIDEO_QUEUE: usize = 4;
/// Maximum queued 20 ms audio packets (~160 ms).
const MAX_AUDIO_QUEUE: usize = 8;
/// Disconnect a silent/half-open peer if no packets arrive or ICE never connects.
const IDLE_DISCONNECT_TIMEOUT: Duration = Duration::from_secs(20);

static INIT_CRYPTO: Once = Once::new();

pub(crate) fn ensure_crypto_provider() {
    INIT_CRYPTO.call_once(|| {
        str0m::crypto::from_feature_flags().install_process_default();
    });
}

pub struct VideoFrame {
    pub data: Vec<u8>,
    pub pts_us: u64,
    pub keyframe: bool,
}

pub struct AudioPacket {
    pub data: Vec<u8>,
    pub pts_us: u64,
}

#[derive(Default)]
struct OutboundQueues {
    video: VecDeque<VideoFrame>,
    audio: VecDeque<AudioPacket>,
    control: VecDeque<String>,
}

/// Active WebRTC session for one paired browser client.
pub struct WebRtcSession {
    queues: Arc<Mutex<OutboundQueues>>,
    wake_tx: UdpSocket,
    wake_target: SocketAddr,
    stop: Arc<AtomicBool>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl WebRtcSession {
    /// Accept a browser SDP offer, start the ICE-lite/DTLS/SRTP/SCTP session loop, and return the SDP answer.
    pub fn start(
        offer_sdp: &str,
        local_ips: Vec<Ipv4Addr>,
        initial_res: ClientResolution,
        audio_requested: bool,
        callbacks: Arc<dyn WirelessCallbacks>,
    ) -> Result<(Arc<Self>, String), String> {
        ensure_crypto_provider();

        let socket = UdpSocket::bind(SocketAddr::from(([0, 0, 0, 0], 0)))
            .map_err(|e| format!("Failed to bind WebRTC UDP socket: {e}"))?;
        let local_port = socket
            .local_addr()
            .map_err(|e| format!("Failed to inspect WebRTC UDP socket: {e}"))?
            .port();

        let wake_tx = UdpSocket::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .map_err(|e| format!("Failed to bind WebRTC wakeup socket: {e}"))?;
        let wake_src_addr = wake_tx
            .local_addr()
            .map_err(|e| format!("Failed to inspect wakeup socket: {e}"))?;
        let wake_target = SocketAddr::from(([127, 0, 0, 1], local_port));

        let mut builder = Rtc::builder().set_ice_lite(true);
        // Restrict negotiation to H.264 (hardware MediaCodec) + Opus (48 kHz stereo).
        builder = builder.clear_codecs().enable_h264(true).enable_opus(true, false);
        let mut rtc = builder.build(Instant::now());

        let mut candidate_ips = local_ips;
        if candidate_ips.is_empty() {
            candidate_ips.push(Ipv4Addr::LOCALHOST);
        }
        let mut added_any = false;
        for ip in &candidate_ips {
            let addr = SocketAddr::new(IpAddr::V4(*ip), local_port);
            if let Ok(cand) = Candidate::host(addr, "udp") {
                rtc.add_local_candidate(cand);
                added_any = true;
            }
        }
        if !added_any {
            return Err("No valid local IP address available for WebRTC ICE candidates".into());
        }

        let primary_local_addr = SocketAddr::new(IpAddr::V4(candidate_ips[0]), local_port);

        let offer = SdpOffer::from_sdp_string(offer_sdp)
            .map_err(|e| format!("Invalid SDP offer: {e}"))?;
        let answer = rtc
            .sdp_api()
            .accept_offer(offer)
            .map_err(|e| format!("Failed to accept SDP offer: {e}"))?;
        let answer_sdp = answer.to_sdp_string();
        let negotiated_audio = audio_requested && answer_sdp.contains("\nm=audio ");

        let queues = Arc::new(Mutex::new(OutboundQueues::default()));
        let stop = Arc::new(AtomicBool::new(false));

        let session_queues = Arc::clone(&queues);
        let session_stop = Arc::clone(&stop);
        let join = thread::Builder::new()
            .name("wireless-webrtc".into())
            .spawn(move || {
                run_session_loop(
                    rtc,
                    socket,
                    primary_local_addr,
                    wake_src_addr,
                    session_queues,
                    session_stop,
                    initial_res,
                    negotiated_audio,
                    callbacks,
                );
            })
            .map_err(|e| format!("Failed to spawn WebRTC session thread: {e}"))?;

        let session = Arc::new(Self {
            queues,
            wake_tx,
            wake_target,
            stop,
            join: Mutex::new(Some(join)),
        });

        Ok((session, answer_sdp))
    }

    pub fn push_video_frame(&self, frame: VideoFrame) {
        if self.stop.load(Ordering::Relaxed) {
            return;
        }
        {
            let mut q = self.queues.lock().unwrap();
            if q.video.len() >= MAX_VIDEO_QUEUE {
                // Prefer keeping keyframes intact when shedding load.
                if let Some(pos) = q.video.iter().position(|f| !f.keyframe) {
                    q.video.remove(pos);
                } else {
                    q.video.pop_front();
                }
            }
            q.video.push_back(frame);
        }
        self.wake();
    }

    pub fn push_audio_packet(&self, packet: AudioPacket) {
        if self.stop.load(Ordering::Relaxed) {
            return;
        }
        {
            let mut q = self.queues.lock().unwrap();
            while q.audio.len() >= MAX_AUDIO_QUEUE {
                q.audio.pop_front();
            }
            q.audio.push_back(packet);
        }
        self.wake();
    }

    pub fn send_control(&self, json: String) {
        if self.stop.load(Ordering::Relaxed) {
            return;
        }
        {
            let mut q = self.queues.lock().unwrap();
            if q.control.len() < 32 {
                q.control.push_back(json);
            }
        }
        self.wake();
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.wake();
        if let Some(handle) = self.join.lock().unwrap().take() {
            // Avoid deadlocking if called from inside a callback on the WebRTC thread itself.
            if handle.thread().id() != thread::current().id() {
                let _ = handle.join();
            }
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn wake(&self) {
        let _ = self.wake_tx.send_to(&[1u8], self.wake_target);
    }
}

impl Drop for WebRtcSession {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.wake();
    }
}

#[allow(clippy::too_many_arguments)]
fn run_session_loop(
    mut rtc: Rtc,
    socket: UdpSocket,
    primary_local_addr: SocketAddr,
    wake_src_addr: SocketAddr,
    queues: Arc<Mutex<OutboundQueues>>,
    stop: Arc<AtomicBool>,
    initial_res: ClientResolution,
    audio_requested: bool,
    callbacks: Arc<dyn WirelessCallbacks>,
) {
    let mut video_mid: Option<Mid> = None;
    let mut audio_mid: Option<Mid> = None;
    let mut channel_id: Option<ChannelId> = None;
    let mut connected_notified = false;
    let mut video_pts_origin_us: Option<u64> = None;
    let mut audio_pts_origin_us: Option<u64> = None;
    let mut last_rx = Instant::now();
    let mut recv_buf = vec![0u8; 65536];

    while !stop.load(Ordering::Relaxed) && rtc.is_alive() {
        // 1. Drain outbound media and control queues into str0m.
        let (videos, audios, controls) = {
            let mut q = queues.lock().unwrap();
            (
                std::mem::take(&mut q.video),
                std::mem::take(&mut q.audio),
                std::mem::take(&mut q.control),
            )
        };

        if let Some(cid) = channel_id {
            if !controls.is_empty() {
                if let Some(mut ch) = rtc.channel(cid) {
                    for msg in controls {
                        let _ = ch.write(false, msg.as_bytes());
                    }
                }
            }
        }

        if connected_notified {
            if let Some(mid) = video_mid {
                for frame in videos {
                    if let Some(writer) = rtc.writer(mid) {
                        let pt = writer
                            .payload_params()
                            .find(|p| {
                                p.spec().codec == Codec::H264
                                    && p.spec().format.packetization_mode == Some(1)
                            })
                            .or_else(|| {
                                writer
                                    .payload_params()
                                    .find(|p| p.spec().codec == Codec::H264)
                            })
                            .or_else(|| writer.payload_params().next())
                            .map(|p| p.pt());
                        if let Some(pt) = pt {
                            let origin = *video_pts_origin_us.get_or_insert(frame.pts_us);
                            let delta_us = frame.pts_us.saturating_sub(origin);
                            let pts_90k = (delta_us.saturating_mul(90)) / 1000;
                            let time = MediaTime::new(pts_90k, Frequency::NINETY_KHZ);
                            if let Err(err) = writer.write(pt, Instant::now(), time, frame.data) {
                                log::debug!("WebRTC video write error: {err}");
                            }
                        }
                    }
                }
            }

            if let Some(mid) = audio_mid {
                for packet in audios {
                    if let Some(writer) = rtc.writer(mid) {
                        let pt = writer
                            .payload_params()
                            .find(|p| p.spec().codec == Codec::Opus)
                            .or_else(|| writer.payload_params().next())
                            .map(|p| p.pt());
                        if let Some(pt) = pt {
                            // 20 ms at 48 kHz = 960 RTP clock ticks (RFC 7587).
                            let origin = *audio_pts_origin_us.get_or_insert(packet.pts_us);
                            let samples = packet.pts_us.saturating_sub(origin) * 48 / 1000;
                            let time = MediaTime::new(samples, Frequency::FORTY_EIGHT_KHZ);
                            if let Err(err) = writer.write(pt, Instant::now(), time, packet.data) {
                                log::debug!("WebRTC audio write error: {err}");
                            }
                        }
                    }
                }
            }
        }

        // 2. Poll str0m outputs until it gives us the next timeout instant.
        let timeout = loop {
            match rtc.poll_output() {
                Ok(Output::Timeout(t)) => break t,
                Ok(Output::Transmit(tx)) => {
                    if let Err(err) = socket.send_to(&tx.contents, tx.destination) {
                        log::debug!("WebRTC UDP send to {} failed: {err}", tx.destination);
                    }
                }
                Ok(Output::Event(ev)) => match ev {
                    Event::MediaAdded(added) => {
                        log::info!(
                            "WebRTC media added: {:?} kind={:?} dir={:?}",
                            added.mid,
                            added.kind,
                            added.direction
                        );
                        match added.kind {
                            MediaKind::Video => {
                                video_mid = Some(added.mid);
                                if connected_notified {
                                    callbacks.on_request_keyframe();
                                }
                            }
                            MediaKind::Audio => audio_mid = Some(added.mid),
                        }
                    }
                    Event::IceConnectionStateChange(state) => {
                        log::info!("WebRTC ICE state: {state:?}");
                        match state {
                            IceConnectionState::Connected | IceConnectionState::Completed => {
                                if !connected_notified {
                                    connected_notified = true;
                                    callbacks.on_client_connected(initial_res, audio_requested);
                                }
                                callbacks.on_request_keyframe();
                            }
                            IceConnectionState::Disconnected => {
                                stop.store(true, Ordering::SeqCst);
                                break Instant::now();
                            }
                            _ => {}
                        }
                    }
                    Event::ChannelOpen(cid, label) => {
                        log::info!("WebRTC DataChannel open: {label}");
                        channel_id = Some(cid);
                        callbacks.on_request_keyframe();
                    }
                    Event::ChannelClose(_) => {
                        channel_id = None;
                    }
                    Event::ChannelData(data) => {
                        last_rx = Instant::now();
                        if !data.binary {
                            if let Ok(text) = std::str::from_utf8(&data.data) {
                                if let Some(msg) = parse_client_message(text) {
                                    match msg {
                                        ClientMessage::Input(ev) => callbacks.on_input(ev),
                                        ClientMessage::Resize(res) => {
                                            callbacks.on_client_resized(res)
                                        }
                                        ClientMessage::RequestKeyframe => {
                                            callbacks.on_request_keyframe()
                                        }
                                        ClientMessage::Ping(ts) => {
                                            if let Some(mut ch) = rtc.channel(data.id) {
                                                let pong = format!(r#"{{"t":"pong","ts":{ts}}}"#);
                                                let _ = ch.write(false, pong.as_bytes());
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Event::KeyframeRequest(_) => {
                        callbacks.on_request_keyframe();
                    }
                    _ => {}
                },
                Err(err) => {
                    log::warn!("WebRTC poll_output error: {err}");
                    stop.store(true, Ordering::SeqCst);
                    break Instant::now();
                }
            }
        };

        if stop.load(Ordering::Relaxed) || !rtc.is_alive() {
            break;
        }

        let now = Instant::now();
        if now.saturating_duration_since(last_rx) > IDLE_DISCONNECT_TIMEOUT {
            log::info!("WebRTC peer timed out after {:?} of inactivity", IDLE_DISCONNECT_TIMEOUT);
            break;
        }

        // 3. Block on UDP recv until either a packet/wakeup arrives or str0m's timeout fires.
        let wait = timeout
            .saturating_duration_since(now)
            .clamp(Duration::from_millis(1), Duration::from_millis(50));
        let _ = socket.set_read_timeout(Some(wait));

        match socket.recv_from(&mut recv_buf) {
            Ok((n, src)) => {
                if src == wake_src_addr {
                    // Internal wakeup from outbound video/audio/control queue; drain immediately.
                    let _ = rtc.handle_input(Input::Timeout(Instant::now()));
                    continue;
                }
                last_rx = Instant::now();
                let local_addr_for_rx = if src.is_ipv4() && src.ip().is_loopback() {
                    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), primary_local_addr.port())
                } else {
                    primary_local_addr
                };
                if let Ok(receive) =
                    Receive::new(Protocol::Udp, src, local_addr_for_rx, &recv_buf[..n])
                {
                    if let Err(err) = rtc.handle_input(Input::Receive(Instant::now(), receive)) {
                        log::debug!("WebRTC handle_input receive error: {err}");
                    }
                }
            }
            Err(err)
                if err.kind() == std::io::ErrorKind::WouldBlock
                    || err.kind() == std::io::ErrorKind::TimedOut =>
            {
                if let Err(err) = rtc.handle_input(Input::Timeout(Instant::now())) {
                    log::debug!("WebRTC handle_input timeout error: {err}");
                }
            }
            Err(err) => {
                log::warn!("WebRTC UDP recv error: {err}");
                break;
            }
        }
    }

    stop.store(true, Ordering::SeqCst);
    callbacks.on_input(RemoteInputEvent::ReleaseAll);
    if connected_notified {
        callbacks.on_client_disconnected();
    }
    log::info!("WebRTC session loop exited");
}
