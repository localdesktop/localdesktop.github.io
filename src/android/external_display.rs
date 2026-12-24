use android_activity::{input::Keycode, AndroidApp};
use egui::{vec2, Vec2};
use std::{
    sync::{Mutex, PoisonError},
    time::Duration,
};

use jni::{
    objects::{JClass, JObject, JString},
    sys::{jboolean, jfloat, jint, jlong, JNI_TRUE},
    JNIEnv,
};
use ndk::native_window::NativeWindow;

use crate::android::{
    accessibility::is_new_key,
    app::event_loop::{send_event, AppUserEvent},
    desktop::scancode,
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

/// A mouse or a pen, or a finger on the external display.
#[derive(Debug, Clone, Copy)]
pub struct PointerEvent {
    /// Where on the screen, in its pixels, or how far a phone's mouse moved when `relative`.
    pub at: Vec2,
    pub relative: bool,
    /// `MotionEvent.getButtonState()`.
    pub buttons: i32,
    /// `AXIS_HSCROLL` and `AXIS_VSCROLL`, in wheel notches.
    pub scroll: Vec2,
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

pub fn hide_keyboard(android_app: &AndroidApp) {
    call_java(android_app, "ExternalDisplay", "hideKeyboard", |_| {
        Ok(vec![])
    });
}

/// The Android keyboard now types into a field for this: see Android's `InputType`.
pub fn set_input_type(android_app: &AndroidApp, input_type: i32) {
    call_java(android_app, "ExternalDisplay", "setInputType", |_| {
        Ok(vec![input_type.into()])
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
        at: vec2(x, y),
        relative: relative == JNI_TRUE,
        buttons,
        scroll: vec2(scroll_x, scroll_y),
    }));
}

/// A key from the Android keyboard, or one that reached another window than the desktop's.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_TrackpadControls_nativeOnKey(
    _env: JNIEnv,
    _class: JClass,
    down: jboolean,
    key_code: jint,
    scan_code: jint,
    time: jlong,
) {
    let pressed = down == JNI_TRUE;
    if let Some(scancode) = scancode(Keycode::from(key_code as u32), scan_code) {
        if is_new_key(scan_code, pressed, time) {
            send_event(AppUserEvent::Key { scancode, pressed });
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_PhoneKeyboard_nativeOnInset(
    _env: JNIEnv,
    _class: JClass,
    covered: jint,
    end: jint,
) {
    send_event(AppUserEvent::KeyboardInset { covered, end });
}

/// The Android keyboard typed `text` in place of what was `removed` before the cursor.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_PhoneKeyboard_nativeOnText(
    mut env: JNIEnv,
    _class: JClass,
    removed: JString,
    text: JString,
) {
    let mut string = |it: &JString| env.get_string(it).map(String::from).unwrap_or_default();
    send_event(AppUserEvent::Typed {
        removed: string(&removed),
        text: string(&text),
    });
}
