//! Android bridge for the universal browser-based Wireless Display mode.
//!
//! Connects the platform-independent `core::wireless::WirelessServer` (HTTP + PIN/QR + WebRTC)
//! with `WirelessDisplay.java` (settings, `MediaCodec` H.264 surface encoder, pairing UI,
//! foreground service), `external_display`, and `Speaker.java`, which hands what it plays to
//! `WirelessAudioEncoder.java`.

use std::sync::{Arc, Mutex, OnceLock};

use android_activity::AndroidApp;
use egui::{vec2, Vec2};
use jni::objects::{JByteArray, JClass, JString};
use jni::sys::{jboolean, jbyteArray, jint, jlong, JNI_TRUE};
use jni::JNIEnv;

use crate::android::app::event_loop::{send_event, AppUserEvent};
use crate::android::external_display::{with_surfaces, PointerEvent};
use crate::android::utils::ndk::call_java;
use crate::core::wireless::{
    generate_qr_matrix, ClientResolution, RemoteInputEvent, WirelessCallbacks, WirelessServer,
    WirelessStatus,
};

static ANDROID_APP: OnceLock<AndroidApp> = OnceLock::new();
static SERVER: Mutex<Option<Arc<WirelessServer>>> = Mutex::new(None);

/// Doesn't keep `SERVER` locked: the server calls back into it, also from its own threads.
fn server() -> Option<Arc<WirelessServer>> {
    SERVER.lock().unwrap().clone()
}

/// True while the wireless display HTTP/WebRTC server is running.
pub fn is_running() -> bool {
    server().is_some()
}

/// Called from `PolarBearApp::resumed` once the compositor is active.
pub fn on_resumed(android_app: &AndroidApp) {
    ANDROID_APP.get_or_init(|| android_app.clone());
    call_java(android_app, "WirelessDisplay", "bindActivity", |_| {
        Ok(vec![])
    });
}

/// Turn it on if it isn't, and show how to connect.
pub fn open(android_app: &AndroidApp) {
    call_java(android_app, "WirelessDisplay", "open", |_| Ok(vec![]));
}

struct AndroidWirelessCallbacks {
    android_app: AndroidApp,
}

impl WirelessCallbacks for AndroidWirelessCallbacks {
    fn on_client_connected(&self, res: ClientResolution, audio: bool) {
        self.on_client_resized(res);
        if audio {
            call_java(&self.android_app, "WirelessAudioEncoder", "start", |_| {
                Ok(vec![])
            });
        }
    }

    fn on_client_resized(&self, res: ClientResolution) {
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
        call_java(&self.android_app, "WirelessAudioEncoder", "stop", |_| {
            Ok(vec![])
        });
        call_java(&self.android_app, "WirelessDisplay", "stopEncoder", |_| {
            Ok(vec![])
        });
    }

    fn on_request_keyframe(&self) {
        call_java(
            &self.android_app,
            "WirelessDisplay",
            "requestKeyFrame",
            |_| Ok(vec![]),
        );
        send_event(AppUserEvent::WirelessRedraw);
    }

    fn on_input(&self, event: RemoteInputEvent) {
        let pointer = |at, screen, buttons, scroll| {
            send_event(AppUserEvent::ExternalPointer(PointerEvent {
                at,
                screen,
                buttons,
                scroll,
                pen: None,
            }));
        };
        match event {
            RemoteInputEvent::PointerMoveAbs {
                x_norm,
                y_norm,
                buttons,
            } => {
                let ours = with_surfaces(|surfaces| {
                    let mut surfaces = surfaces.iter();
                    let (id, surface) = surfaces.find(|(_, it)| it.is_wireless)?;
                    Some((*id, surface.size))
                });
                if let Some((id, (width, height))) = ours {
                    let at = vec2(x_norm * width as f32, y_norm * height as f32);
                    pointer(at, Some(id), buttons, Vec2::ZERO);
                }
            }
            RemoteInputEvent::PointerMoveRel { dx, dy, buttons } => {
                pointer(vec2(dx, dy), None, buttons, Vec2::ZERO);
            }
            RemoteInputEvent::PointerWheel {
                scroll_x,
                scroll_y,
                buttons,
            } => pointer(Vec2::ZERO, None, buttons, vec2(scroll_x, scroll_y)),
            RemoteInputEvent::Key { scancode, pressed } => {
                send_event(AppUserEvent::Key { scancode, pressed });
            }
            RemoteInputEvent::ReleaseAll => send_event(AppUserEvent::ReleaseInput),
        }
    }

    fn on_status_changed(&self, status: WirelessStatus) {
        call_java(
            &self.android_app,
            "WirelessDisplay",
            "onStatusChanged",
            |env| {
                Ok(vec![
                    status.running.into(),
                    (status.port as i32).into(),
                    env.new_string(&status.pin)?.into(),
                    status.connected.into(),
                    (status.width as i32).into(),
                    (status.height as i32).into(),
                    status.audio_active.into(),
                ])
            },
        );
    }
}

// ----------------------------------------------------------------------------
// Java -> Rust JNI entry points
// ----------------------------------------------------------------------------

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_WirelessDisplay_nativeStart(
    _env: JNIEnv,
    _class: JClass,
    port: jint,
    audio: jboolean,
) {
    let mut server = SERVER.lock().unwrap();
    let (None, Some(android_app)) = (&*server, ANDROID_APP.get()) else {
        return;
    };
    let audio = audio == JNI_TRUE && AndroidApp::sdk_version() >= 29;
    let start = |port| {
        let callbacks = Arc::new(AndroidWirelessCallbacks {
            android_app: android_app.clone(),
        });
        WirelessServer::start(port, audio, callbacks)
    };
    // Any free port if another app has the configured one.
    let started = start(port as u16).or_else(|error| {
        log::warn!("[WirelessDisplay] failed to start server on port {port}: {error}");
        start(0)
    });
    match started {
        Ok(started) => *server = Some(Arc::new(started)),
        Err(error) => log::error!("[WirelessDisplay] failed to start server: {error}"),
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_WirelessDisplay_nativeStop(
    _env: JNIEnv,
    _class: JClass,
) {
    let server = SERVER.lock().unwrap().take();
    if let Some(server) = server {
        server.stop();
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

/// The size the encoder settled on, which can differ from what the viewer asked for.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_WirelessDisplay_nativeOnResolution(
    _env: JNIEnv,
    _class: JClass,
    width: jint,
    height: jint,
) {
    if let Some(server) = server() {
        server.notify_actual_resolution(width as u32, height as u32);
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_WirelessDisplay_nativeOnEncodedVideo(
    env: JNIEnv,
    _class: JClass,
    data: JByteArray,
    pts_us: jlong,
    keyframe: jboolean,
) {
    if let (Some(server), Ok(bytes)) = (server(), env.convert_byte_array(data)) {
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
    if let (Some(server), Ok(bytes)) = (server(), env.convert_byte_array(data)) {
        server.push_audio_packet(bytes, pts_us.max(0) as u64);
    }
}
