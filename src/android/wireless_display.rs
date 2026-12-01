//! Android bridge for the universal browser-based Wireless Display mode.
//!
//! Connects the platform-independent `core::wireless::WirelessServer` (HTTP + PIN/QR + WebRTC)
//! with `WirelessDisplay.java` (`MediaCodec` H.264 surface encoder, pairing UI, foreground
//! service, NsdManager mDNS), `external_display`, `accessibility`, and `wireless_audio`.

use std::collections::HashSet;
use std::fs;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use jni::objects::{JByteArray, JClass, JObject, JString, JValue};
use jni::sys::{jboolean, jbyteArray, jfloat, jint, jlong, jobject, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use winit::event::ElementState;
use winit::event_loop::EventLoopProxy;
use winit::platform::android::activity::AndroidApp;

use crate::android::accessibility::{self, AppUserEvent};
use crate::android::external_display::{self, ExternalSurface, PointerEvent};
use crate::android::utils::application_context::get_application_context;
use crate::android::utils::ndk::run_in_jvm;
use crate::android::wireless_audio;
use crate::core::config;
use crate::core::wireless::{
    generate_qr_matrix, ClientResolution, RemoteInputEvent, WirelessCallbacks, WirelessConfig,
    WirelessServer, WirelessStatus,
};

/// Touching this file inside the guest opens the Wireless Display pairing dialog on Android.
const WIRELESS_DIALOG_REQUEST: &str = "tmp/localdesktop-wireless";

struct BridgeState {
    proxy: Option<EventLoopProxy<AppUserEvent>>,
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

pub fn register_event_loop_proxy(proxy: EventLoopProxy<AppUserEvent>) {
    bridge().lock().unwrap().proxy = Some(proxy.clone());
    watch_dialog_requests(proxy);
}

fn watch_dialog_requests(proxy: EventLoopProxy<AppUserEvent>) {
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

/// True while the wireless display HTTP/WebRTC server is running.
pub fn is_running() -> bool {
    bridge().lock().unwrap().server.is_some()
}

/// Called from `PolarBearApp::resumed` once the compositor is active.
pub fn on_resumed(android_app: AndroidApp) {
    {
        let mut b = bridge().lock().unwrap();
        b.android_app = Some(android_app.clone());
    }
    run_in_jvm(call_bind_activity, android_app.clone());

    let cfg = get_application_context().local_config.wireless.clone();
    if cfg.enabled && !is_running() {
        start_server(cfg.port, cfg.audio);
    } else if is_running() {
        if let Some(server) = bridge().lock().unwrap().server.clone() {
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
    run_in_jvm(call_show_pairing_dialog, android_app);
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

    let audio_enabled = audio_pref && wireless_audio::is_supported();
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
    wireless_audio::stop();
    let (server, android_app) = {
        let mut b = bridge().lock().unwrap();
        (b.server.take(), b.android_app.clone())
    };
    if let Some(server) = server {
        server.stop();
    }
    if let Some(app) = android_app {
        run_in_jvm(call_stop_encoder, app);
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
        {
            let mut b = bridge().lock().unwrap();
            b.width = res.width;
            b.height = res.height;
        }
        let fps = if res.width > 1920 { 30 } else { 60 };
        let dpi = res.density_dpi();
        let w = res.width as i32;
        let h = res.height as i32;
        run_in_jvm(
            move |env, app| call_start_encoder(env, app, w, h, dpi, fps),
            self.android_app.clone(),
        );
        if audio {
            wireless_audio::start(self.android_app.clone());
        }
    }

    fn on_client_resized(&self, res: ClientResolution) {
        {
            let mut b = bridge().lock().unwrap();
            b.width = res.width;
            b.height = res.height;
        }
        let fps = if res.width > 1920 { 30 } else { 60 };
        let dpi = res.density_dpi();
        let w = res.width as i32;
        let h = res.height as i32;
        run_in_jvm(
            move |env, app| call_start_encoder(env, app, w, h, dpi, fps),
            self.android_app.clone(),
        );
    }

    fn on_client_disconnected(&self) {
        wireless_audio::stop();
        run_in_jvm(call_stop_encoder, self.android_app.clone());
    }

    fn on_request_keyframe(&self) {
        run_in_jvm(call_request_keyframe, self.android_app.clone());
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
                let state = if pressed {
                    ElementState::Pressed
                } else {
                    ElementState::Released
                };
                accessibility::inject_key(scancode, state, now_ms);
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
                    accessibility::inject_key(scancode, ElementState::Released, now_ms);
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

fn load_wireless_class<'local>(
    env: &mut JNIEnv<'local>,
    android_app: &AndroidApp,
) -> jni::errors::Result<(JObject<'local>, JClass<'local>)> {
    let activity = unsafe { JObject::from_raw(android_app.activity_as_ptr() as jobject) };
    let loader = env
        .call_method(&activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
        .l()?;
    let name = env.new_string("io.github.localdesktop.WirelessDisplay")?;
    let class = env
        .call_method(
            &loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[(&name).into()],
        )?
        .l()?;
    Ok((activity, JClass::from(class)))
}

fn call_bind_activity(env: &mut JNIEnv, android_app: &AndroidApp) {
    let res = (|| -> jni::errors::Result<()> {
        let (activity, class) = load_wireless_class(env, android_app)?;
        env.call_static_method(
            class,
            "bindActivity",
            "(Landroid/app/Activity;)V",
            &[(&activity).into()],
        )?;
        Ok(())
    })();
    if let Err(err) = res {
        log::warn!("[WirelessDisplay] bindActivity failed: {err}");
        let _ = env.exception_clear();
    }
}

fn call_show_pairing_dialog(env: &mut JNIEnv, android_app: &AndroidApp) {
    let res = (|| -> jni::errors::Result<()> {
        let (activity, class) = load_wireless_class(env, android_app)?;
        env.call_static_method(
            class,
            "showPairingDialog",
            "(Landroid/app/Activity;)V",
            &[(&activity).into()],
        )?;
        Ok(())
    })();
    if let Err(err) = res {
        log::warn!("[WirelessDisplay] showPairingDialog failed: {err}");
        let _ = env.exception_clear();
    }
}

fn call_start_encoder(
    env: &mut JNIEnv,
    android_app: &AndroidApp,
    width: i32,
    height: i32,
    dpi: i32,
    fps: i32,
) {
    let res = (|| -> jni::errors::Result<()> {
        let (activity, class) = load_wireless_class(env, android_app)?;
        env.call_static_method(
            class,
            "startEncoder",
            "(Landroid/app/Activity;IIII)V",
            &[
                (&activity).into(),
                JValue::Int(width),
                JValue::Int(height),
                JValue::Int(dpi),
                JValue::Int(fps),
            ],
        )?;
        Ok(())
    })();
    if let Err(err) = res {
        log::warn!("[WirelessDisplay] startEncoder failed: {err}");
        let _ = env.exception_clear();
    }
}

fn call_stop_encoder(env: &mut JNIEnv, android_app: &AndroidApp) {
    let res = (|| -> jni::errors::Result<()> {
        let (activity, class) = load_wireless_class(env, android_app)?;
        env.call_static_method(
            class,
            "stopEncoder",
            "(Landroid/app/Activity;)V",
            &[(&activity).into()],
        )?;
        Ok(())
    })();
    if let Err(err) = res {
        log::warn!("[WirelessDisplay] stopEncoder failed: {err}");
        let _ = env.exception_clear();
    }
}

fn call_request_keyframe(env: &mut JNIEnv, android_app: &AndroidApp) {
    let res = (|| -> jni::errors::Result<()> {
        let (_activity, class) = load_wireless_class(env, android_app)?;
        env.call_static_method(class, "requestKeyFrame", "()V", &[])?;
        Ok(())
    })();
    if let Err(err) = res {
        log::debug!("[WirelessDisplay] requestKeyFrame failed: {err}");
        let _ = env.exception_clear();
    }
}

fn push_status_to_java(android_app: &AndroidApp, status: WirelessStatus) {
    run_in_jvm(
        move |env, app| {
            let res = (|| -> jni::errors::Result<()> {
                let (activity, class) = load_wireless_class(env, app)?;
                let pin = env.new_string(&status.pin)?;
                let qr_token = env.new_string(&status.qr_token)?;
                env.call_static_method(
                    class,
                    "onStatusChanged",
                    "(Landroid/app/Activity;ZILjava/lang/String;Ljava/lang/String;ZIIZ)V",
                    &[
                        (&activity).into(),
                        JValue::Bool(u8::from(status.running)),
                        JValue::Int(status.port as i32),
                        (&pin).into(),
                        (&qr_token).into(),
                        JValue::Bool(u8::from(status.connected)),
                        JValue::Int(status.width as i32),
                        JValue::Int(status.height as i32),
                        JValue::Bool(u8::from(status.audio_active)),
                    ],
                )?;
                Ok(())
            })();
            if let Err(err) = res {
                log::warn!("[WirelessDisplay] onStatusChanged failed: {err}");
                let _ = env.exception_clear();
            }
        },
        android_app.clone(),
    );
}

fn query_local_ips_from_java(android_app: &AndroidApp) -> Vec<Ipv4Addr> {
    let Ok(vm) = (unsafe { jni::JavaVM::from_raw(android_app.vm_as_ptr() as *mut _) }) else {
        return Vec::new();
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return Vec::new();
    };
    let res = (|| -> jni::errors::Result<Vec<Ipv4Addr>> {
        let (_activity, class) = load_wireless_class(&mut env, android_app)?;
        let csv_obj = env
            .call_static_method(class, "getLocalIpv4Csv", "()Ljava/lang/String;", &[])?
            .l()?;
        if csv_obj.is_null() {
            return Ok(Vec::new());
        }
        let csv: String = env.get_string(&JString::from(csv_obj))?.into();
        Ok(csv
            .split(',')
            .filter_map(|s| s.trim().parse::<Ipv4Addr>().ok())
            .collect())
    })();
    match res {
        Ok(ips) => ips,
        Err(err) => {
            log::warn!("[WirelessDisplay] getLocalIpv4Csv failed: {err}");
            let _ = env.exception_clear();
            Vec::new()
        }
    }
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
    if let Some(server) = bridge().lock().unwrap().server.clone() {
        server.regenerate_pin();
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_WirelessDisplay_nativeDisconnectClient(
    _env: JNIEnv,
    _class: JClass,
) {
    if let Some(server) = bridge().lock().unwrap().server.clone() {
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
    if let Some(server) = bridge().lock().unwrap().server.clone() {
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
    if let Some(server) = bridge().lock().unwrap().server.clone() {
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
    if let Some(server) = bridge().lock().unwrap().server.clone() {
        server.push_audio_packet(bytes, pts_us.max(0) as u64);
    }
}
