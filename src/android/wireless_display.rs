//! Android bridge for the universal browser-based Wireless Display mode.
//!
//! Connects the platform-independent `core::wireless::WirelessServer` (HTTP + PIN/QR + WebRTC)
//! with `WirelessDisplay.java` (`MediaCodec` H.264 surface encoder, pairing UI, foreground
//! service, NsdManager mDNS), `external_display`, `accessibility`, and `Speaker.java`,
//! which hands what it plays to `WirelessAudioEncoder.java`.

use std::collections::HashSet;
use std::fs;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use android_activity::AndroidApp;
use jni::objects::{JByteArray, JClass, JObject, JString};
use jni::sys::{jboolean, jbyteArray, jfloat, jint, jlong, jobject, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;

use crate::android::accessibility::{self, AppUserEvent};
use crate::android::app::event_loop::EventLoopProxy;
use crate::android::external_display::{self, ExternalSurface, PointerEvent};
use crate::android::utils::application_context::get_application_context;
use crate::android::utils::ndk::{call_java, java_class, run_in_jvm};
use crate::core::config;
use crate::core::wireless::{
    generate_qr_matrix, ClientResolution, RemoteInputEvent, WirelessCallbacks, WirelessConfig,
    WirelessServer, WirelessStatus,
};

/// Touching this file inside the guest opens the Wireless Display pairing dialog on Android.
const WIRELESS_DIALOG_REQUEST: &str = "tmp/localdesktop-wireless";

struct BridgeState {
    proxy: Option<EventLoopProxy>,
    android_app: Option<AndroidApp>,
    server: Option<Arc<WirelessServer>>,
    width: u32,
    height: u32,
    last_buttons: i32,
    pressed_keys: HashSet<u32>,
    clock_origin: Instant,
}

impl Default for BridgeState {
    fn default() -> Self {
        Self {
            proxy: None,
            android_app: None,
            server: None,
            width: 1920,
            height: 1080,
            last_buttons: 0,
            pressed_keys: HashSet::new(),
            clock_origin: Instant::now(),
        }
    }
}

static BRIDGE: OnceLock<Mutex<BridgeState>> = OnceLock::new();

fn bridge() -> &'static Mutex<BridgeState> {
    BRIDGE.get_or_init(|| Mutex::new(BridgeState::default()))
}

pub fn register_event_loop_proxy(proxy: EventLoopProxy) {
    bridge().lock().unwrap().proxy = Some(proxy.clone());
    watch_dialog_requests(proxy);
}

fn watch_dialog_requests(proxy: EventLoopProxy) {
    thread::spawn(move || {
        let path = PathBuf::from(config::arch_fs_root()).join(WIRELESS_DIALOG_REQUEST);
        let modified = || fs::metadata(&path).and_then(|it| it.modified()).ok();
        let mut last = modified();
        loop {
            thread::sleep(Duration::from_millis(300));
            let now = modified();
            if now != last {
                last = now;
                if now.is_some()
                    && proxy
                        .send_event(AppUserEvent::WirelessDialogRequested)
                        .is_err()
                {
                    return;
                }
            }
        }
    });
}

/// Doesn't keep the bridge locked: the server calls back into it, also from its own threads.
fn server() -> Option<Arc<WirelessServer>> {
    bridge().lock().unwrap().server.clone()
}

/// True while the wireless display HTTP/WebRTC server is running.
pub fn is_running() -> bool {
    server().is_some()
}

/// Called from `PolarBearApp::resumed` once the compositor is active.
pub fn on_resumed(android_app: AndroidApp) {
    {
        let mut b = bridge().lock().unwrap();
        b.android_app = Some(android_app.clone());
    }
    call_java(&android_app, "WirelessDisplay", "bindActivity", |_| {
        Ok(vec![])
    });

    let cfg = get_application_context().local_config.wireless.clone();
    if cfg.enabled && !is_running() {
        start_server(cfg.port, cfg.audio);
    } else if is_running() {
        if let Some(server) = server() {
            let status = server.status();
            push_status_to_java(&android_app, status);
        }
    }
}

/// Show the Wireless Display pairing QR & PIN dialog (starting the server first if needed).
pub fn show_pairing_dialog(android_app: AndroidApp) {
    if !is_running() {
        let cfg = get_application_context().local_config.wireless.clone();
        start_server(cfg.port, cfg.audio);
    }
    call_java(&android_app, "WirelessDisplay", "showPairingDialog", |_| {
        Ok(vec![])
    });
}

/// Shut down wireless display completely (e.g. when the app is exiting).
pub fn shutdown() {
    stop_server();
}

fn start_server(port: u16, audio_pref: bool) {
    let android_app = {
        let b = bridge().lock().unwrap();
        if b.server.is_some() {
            return;
        }
        b.android_app.clone()
    };
    let Some(android_app) = android_app else {
        log::warn!("[WirelessDisplay] cannot start before Activity is bound");
        return;
    };

    let audio_enabled = audio_pref && AndroidApp::sdk_version() >= 29;
    let callbacks = Arc::new(AndroidWirelessCallbacks {
        android_app: android_app.clone(),
    });
    let cfg = WirelessConfig {
        port,
        audio_enabled,
        version: config::VERSION.to_string(),
    };

    match WirelessServer::start(cfg, callbacks) {
        Ok(server) => {
            let actual_port = server.port();
            bridge().lock().unwrap().server = Some(server);
            log::info!(
                "[WirelessDisplay] server started on port {actual_port} (audio={audio_enabled})"
            );
        }
        Err(err) => {
            log::error!("[WirelessDisplay] failed to start server on port {port}: {err}");
            // Fallback to an ephemeral port if the configured port is occupied.
            if port != 0 {
                let fallback_cfg = WirelessConfig {
                    port: 0,
                    audio_enabled,
                    version: config::VERSION.to_string(),
                };
                let callbacks = Arc::new(AndroidWirelessCallbacks { android_app });
                if let Ok(server) = WirelessServer::start(fallback_cfg, callbacks) {
                    let actual_port = server.port();
                    bridge().lock().unwrap().server = Some(server);
                    log::info!(
                        "[WirelessDisplay] server started on fallback port {actual_port}"
                    );
                }
            }
        }
    }
}

fn stop_server() {
    let (server, android_app) = {
        let mut b = bridge().lock().unwrap();
        (b.server.take(), b.android_app.clone())
    };
    if let Some(server) = server {
        server.stop();
    }
    if let Some(app) = android_app {
        stop_encoders(&app);
    }
}

struct AndroidWirelessCallbacks {
    android_app: AndroidApp,
}

impl WirelessCallbacks for AndroidWirelessCallbacks {
    fn local_ips(&self) -> Vec<Ipv4Addr> {
        query_local_ips_from_java(&self.android_app)
    }

    fn on_client_connected(&self, res: ClientResolution, audio: bool) {
        self.on_client_resized(res);
        if audio {
            call_java(&self.android_app, "WirelessAudioEncoder", "start", |_| {
                Ok(vec![])
            });
        }
    }

    fn on_client_resized(&self, res: ClientResolution) {
        {
            let mut b = bridge().lock().unwrap();
            b.width = res.width;
            b.height = res.height;
        }
        let fps = if res.width > 1920 { 30 } else { 60 };
        call_java(&self.android_app, "WirelessDisplay", "startEncoder", |_| {
            Ok(vec![
                (res.width as i32).into(),
                (res.height as i32).into(),
                res.density_dpi().into(),
                fps.into(),
            ])
        });
    }

    fn on_client_disconnected(&self) {
        stop_encoders(&self.android_app);
    }

    fn on_request_keyframe(&self) {
        call_java(
            &self.android_app,
            "WirelessDisplay",
            "requestKeyFrame",
            |_| Ok(vec![]),
        );
        if let Some(proxy) = bridge().lock().unwrap().proxy.clone() {
            let _ = proxy.send_event(AppUserEvent::WirelessRedraw);
        }
    }

    fn on_input(&self, event: RemoteInputEvent) {
        let now_ms = bridge().lock().unwrap().clock_origin.elapsed().as_millis() as u64;
        match event {
            RemoteInputEvent::PointerMoveAbs {
                x_norm,
                y_norm,
                buttons,
            } => {
                let (w, h) = {
                    let mut b = bridge().lock().unwrap();
                    b.last_buttons = buttons;
                    (b.width as f64, b.height as f64)
                };
                external_display::push_pointer_event(PointerEvent {
                    x: (x_norm * (w - 1.0).max(0.0)).clamp(0.0, (w - 1.0).max(0.0)),
                    y: (y_norm * (h - 1.0).max(0.0)).clamp(0.0, (h - 1.0).max(0.0)),
                    relative: false,
                    buttons,
                    scroll_x: 0.0,
                    scroll_y: 0.0,
                    time_ms: now_ms,
                });
            }
            RemoteInputEvent::PointerMoveRel { dx, dy, buttons } => {
                bridge().lock().unwrap().last_buttons = buttons;
                external_display::push_pointer_event(PointerEvent {
                    x: dx,
                    y: dy,
                    relative: true,
                    buttons,
                    scroll_x: 0.0,
                    scroll_y: 0.0,
                    time_ms: now_ms,
                });
            }
            RemoteInputEvent::PointerWheel { scroll_x, scroll_y } => {
                let buttons = bridge().lock().unwrap().last_buttons;
                external_display::push_pointer_event(PointerEvent {
                    x: 0.0,
                    y: 0.0,
                    relative: true,
                    buttons,
                    scroll_x,
                    scroll_y,
                    time_ms: now_ms,
                });
            }
            RemoteInputEvent::Key { scancode, pressed } => {
                {
                    let mut b = bridge().lock().unwrap();
                    if pressed {
                        b.pressed_keys.insert(scancode);
                    } else {
                        b.pressed_keys.remove(&scancode);
                    }
                }
                accessibility::inject_key(scancode, pressed);
            }
            RemoteInputEvent::ReleaseAll => {
                let (keys, had_buttons) = {
                    let mut b = bridge().lock().unwrap();
                    let keys: Vec<u32> = b.pressed_keys.drain().collect();
                    let had_buttons = b.last_buttons != 0;
                    b.last_buttons = 0;
                    (keys, had_buttons)
                };
                for scancode in keys {
                    accessibility::inject_key(scancode, false);
                }
                if had_buttons {
                    external_display::push_pointer_event(PointerEvent {
                        x: 0.0,
                        y: 0.0,
                        relative: true,
                        buttons: 0,
                        scroll_x: 0.0,
                        scroll_y: 0.0,
                        time_ms: now_ms,
                    });
                }
            }
        }
    }

    fn on_status_changed(&self, status: WirelessStatus) {
        push_status_to_java(&self.android_app, status);
    }
}

// ----------------------------------------------------------------------------
// Rust -> Java JNI helpers
// ----------------------------------------------------------------------------

fn stop_encoders(android_app: &AndroidApp) {
    call_java(android_app, "WirelessAudioEncoder", "stop", |_| Ok(vec![]));
    call_java(android_app, "WirelessDisplay", "stopEncoder", |_| {
        Ok(vec![])
    });
}

fn push_status_to_java(android_app: &AndroidApp, status: WirelessStatus) {
    call_java(android_app, "WirelessDisplay", "onStatusChanged", |env| {
        Ok(vec![
            status.running.into(),
            (status.port as i32).into(),
            env.new_string(&status.pin)?.into(),
            env.new_string(&status.qr_token)?.into(),
            status.connected.into(),
            (status.width as i32).into(),
            (status.height as i32).into(),
            status.audio_active.into(),
        ])
    });
}

fn query_local_ips_from_java(android_app: &AndroidApp) -> Vec<Ipv4Addr> {
    run_in_jvm(
        |env, app| {
            let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jobject) };
            let csv = (|| -> jni::errors::Result<String> {
                let class = java_class(env, &activity, "WirelessDisplay")?;
                let csv = env
                    .call_static_method(class, "getLocalIpv4Csv", "()Ljava/lang/String;", &[])?
                    .l()?;
                Ok(env.get_string(&JString::from(csv))?.into())
            })();
            csv.unwrap_or_else(|error| {
                log::warn!("[WirelessDisplay] getLocalIpv4Csv failed: {error}");
                let _ = env.exception_clear();
                String::new()
            })
        },
        android_app.clone(),
    )
    .split(',')
    .filter_map(|ip| ip.trim().parse().ok())
    .collect()
}

// ----------------------------------------------------------------------------
// Java -> Rust JNI entry points
// ----------------------------------------------------------------------------

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_WirelessDisplay_nativeSetEnabled(
    _env: JNIEnv,
    _class: JClass,
    enabled: jboolean,
    port: jint,
    audio: jboolean,
) {
    if enabled == JNI_TRUE {
        let p = if (1024..=65535).contains(&port) {
            port as u16
        } else {
            get_application_context().local_config.wireless.port
        };
        start_server(p, audio == JNI_TRUE);
    } else {
        stop_server();
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_WirelessDisplay_nativeToggle(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    if is_running() {
        stop_server();
        JNI_FALSE
    } else {
        let cfg = get_application_context().local_config.wireless.clone();
        start_server(cfg.port, cfg.audio);
        if is_running() {
            JNI_TRUE
        } else {
            JNI_FALSE
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_WirelessDisplay_nativeIsRunning(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    if is_running() {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_WirelessDisplay_nativeRegeneratePin(
    _env: JNIEnv,
    _class: JClass,
) {
    if let Some(server) = server() {
        server.regenerate_pin();
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_WirelessDisplay_nativeDisconnectClient(
    _env: JNIEnv,
    _class: JClass,
) {
    if let Some(server) = server() {
        server.disconnect_client();
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_WirelessDisplay_nativeGetQrMatrix(
    mut env: JNIEnv,
    _class: JClass,
    url: JString,
) -> jbyteArray {
    let Ok(url_str) = env.get_string(&url) else {
        return std::ptr::null_mut();
    };
    let url_str: String = url_str.into();
    let Ok((width, modules)) = generate_qr_matrix(&url_str) else {
        return std::ptr::null_mut();
    };
    let mut packed = Vec::with_capacity(2 + modules.len());
    packed.extend_from_slice(&(width as u16).to_be_bytes());
    packed.extend_from_slice(&modules);
    env.byte_array_from_slice(&packed)
        .map(|arr| arr.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_WirelessDisplay_nativeSurfaceChanged(
    env: JNIEnv,
    _class: JClass,
    surface: JObject,
    width: jint,
    height: jint,
    density_dpi: jint,
    refresh_rate: jfloat,
) {
    let Some(ext_surface) = ExternalSurface::from_java_surface(
        &env,
        &surface,
        width,
        height,
        density_dpi,
        refresh_rate,
        true,
    ) else {
        log::warn!("[WirelessDisplay] MediaCodec input surface has no native window");
        return;
    };
    log::info!(
        "[WirelessDisplay] encoder surface ready: {width}x{height} at {density_dpi} dpi ({refresh_rate} Hz)"
    );
    {
        let mut b = bridge().lock().unwrap();
        b.width = width.max(1) as u32;
        b.height = height.max(1) as u32;
    }
    external_display::set_wireless_surface(ext_surface);
    if let Some(server) = server() {
        server.notify_actual_resolution(width.max(1) as u32, height.max(1) as u32);
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_WirelessDisplay_nativeSurfaceDestroyed(
    _env: JNIEnv,
    _class: JClass,
) {
    log::info!("[WirelessDisplay] encoder surface destroyed");
    external_display::clear_wireless_surface();
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_WirelessDisplay_nativeOnEncodedVideo(
    env: JNIEnv,
    _class: JClass,
    data: JByteArray,
    pts_us: jlong,
    keyframe: jboolean,
) {
    let Ok(bytes) = env.convert_byte_array(data) else {
        return;
    };
    if let Some(server) = server() {
        server.push_video_frame(bytes, pts_us.max(0) as u64, keyframe == JNI_TRUE);
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_WirelessAudioEncoder_nativeOnEncodedAudio(
    env: JNIEnv,
    _class: JClass,
    data: JByteArray,
    pts_us: jlong,
) {
    let Ok(bytes) = env.convert_byte_array(data) else {
        return;
    };
    if let Some(server) = server() {
        server.push_audio_packet(bytes, pts_us.max(0) as u64);
    }
}
