use android_activity::{input::Keycode, AndroidApp};
use std::{
    sync::{Mutex, PoisonError},
    time::Duration,
};

use jni::{
    objects::{JClass, JObject},
    sys::{jboolean, jfloat, jint, JNI_TRUE},
    JNIEnv,
};
use ndk::native_window::NativeWindow;

use crate::android::{
    app::event_loop::{send_event, AppUserEvent},
    backend::wayland::scancode,
    utils::ndk::call_java,
};

/// Where the desktop is shown on an external monitor or a wireless display.
pub struct ExternalSurface {
    pub window: NativeWindow,
    pub size: (i32, i32),
    pub density_dpi: i32,
    /// Time between two refreshes.
    pub frame_time: Duration,
}

static SURFACE: Mutex<Option<ExternalSurface>> = Mutex::new(None);

/// The surface stays valid while `use_it` runs: Android waits for it before taking it back.
pub fn with_surface<T>(use_it: impl FnOnce(Option<&ExternalSurface>) -> T) -> T {
    use_it(
        SURFACE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref(),
    )
}

fn set_surface(surface: Option<ExternalSurface>) {
    *SURFACE.lock().unwrap_or_else(PoisonError::into_inner) = surface;
    send_event(AppUserEvent::ExternalDisplayChanged);
}

/// A mouse (or touch) on the external display, or a mouse plugged into the phone.
#[derive(Debug, Clone, Copy)]
pub struct PointerEvent {
    /// Where on the display, in its pixels, or how far a phone's mouse moved when `relative`.
    pub x: f64,
    pub y: f64,
    pub relative: bool,
    /// `MotionEvent.getButtonState()`.
    pub buttons: i32,
    /// `AXIS_HSCROLL` and `AXIS_VSCROLL`, in wheel notches.
    pub scroll_x: f64,
    pub scroll_y: f64,
}

/// Start showing the desktop on an external monitor whenever one is connected.
pub fn start(android_app: &AndroidApp) {
    call_java(android_app, "ExternalDisplay", "start", |_| Ok(vec![]));
}

/// Open the Android keyboard, over the trackpad or on the phone's screen.
pub fn show_keyboard(android_app: &AndroidApp) {
    call_java(android_app, "ExternalDisplay", "showKeyboard", |_| {
        Ok(vec![])
    });
}

/// Keep the desktop on the monitor while the app is in the background.
pub fn background(android_app: &AndroidApp) {
    call_java(android_app, "ExternalDisplay", "background", |_| Ok(vec![]));
}

pub fn stop(android_app: &AndroidApp) {
    call_java(android_app, "ExternalDisplay", "stop", |_| Ok(vec![]));
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_ExternalDisplay_nativeSurfaceChanged(
    env: JNIEnv,
    _class: JClass,
    surface: JObject,
    width: jint,
    height: jint,
    density_dpi: jint,
    refresh_rate: jfloat,
) {
    let window = unsafe { NativeWindow::from_surface(env.get_raw(), surface.as_raw()) };
    log::info!("External display surface {width}x{height} at {density_dpi} dpi");
    set_surface(window.map(|window| ExternalSurface {
        window,
        size: (width, height),
        density_dpi,
        frame_time: Duration::from_secs_f32(1.0 / refresh_rate.max(1.0)),
    }));
}

/// The surface must not be drawn to once this returns.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_ExternalDisplay_nativeSurfaceDestroyed(
    _env: JNIEnv,
    _class: JClass,
) {
    log::info!("External display surface destroyed");
    set_surface(None);
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_ExternalDisplay_nativeOnPointer(
    _env: JNIEnv,
    _class: JClass,
    x: jfloat,
    y: jfloat,
    relative: jboolean,
    buttons: jint,
    scroll_x: jfloat,
    scroll_y: jfloat,
) {
    send_event(AppUserEvent::ExternalPointer(PointerEvent {
        x: x as f64,
        y: y as f64,
        relative: relative == JNI_TRUE,
        buttons,
        scroll_x: scroll_x as f64,
        scroll_y: scroll_y as f64,
    }));
}

/// A key from the Android keyboard shown over the trackpad.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_TrackpadControls_nativeOnKey(
    _env: JNIEnv,
    _class: JClass,
    down: jboolean,
    key_code: jint,
) {
    if let Some(scancode) = scancode(Keycode::from(key_code as u32)) {
        send_event(AppUserEvent::Key {
            scancode,
            pressed: down == JNI_TRUE,
        });
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_PhoneKeyboard_nativeOnInset(
    _env: JNIEnv,
    _class: JClass,
    bottom: jint,
) {
    send_event(AppUserEvent::KeyboardInset(bottom));
}
