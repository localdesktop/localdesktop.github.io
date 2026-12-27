use android_activity::{input::Keycode, AndroidApp};
use egui::{vec2, Vec2};
use std::{
    collections::BTreeMap,
    iter,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use jni::{
    objects::{JClass, JObject, JString},
    sys::{jboolean, jfloat, jint, jlong, JNI_FALSE, JNI_TRUE},
    JNIEnv,
};
use ndk::native_window::NativeWindow;

use crate::android::{
    accessibility::{is_for_android, is_new_key},
    app::event_loop::{send_event, AppUserEvent},
    controllers,
    desktop::{scancode, system},
    device_lock,
    utils::ndk::call_java,
};

/// Where the desktop is shown on an external monitor or a wireless display.
pub struct ExternalSurface {
    pub name: String,
    pub is_wireless: bool,
    pub window: NativeWindow,
    pub size: (i32, i32),
    pub density_dpi: i32,
    /// Time between two refreshes.
    pub frame_time: Duration,
}

/// By the ids of their displays.
type Surfaces = BTreeMap<i32, ExternalSurface>;

static SURFACES: Mutex<Surfaces> = Mutex::new(Surfaces::new());

/// The surfaces stay valid while `use_them` runs: Android waits for it before taking one back.
pub fn with_surfaces<T>(use_them: impl FnOnce(&Surfaces) -> T) -> T {
    use_them(&SURFACES.lock().unwrap_or_else(PoisonError::into_inner))
}

fn change_surfaces(change: impl FnOnce(&mut Surfaces)) {
    change(&mut SURFACES.lock().unwrap_or_else(PoisonError::into_inner));
    send_event(AppUserEvent::ExternalDisplayChanged);
}

/// A mouse or a pen, or a finger on the external display.
#[derive(Debug, Clone, Copy)]
pub struct PointerEvent {
    /// Where on that screen, in its pixels, or how far a phone's mouse moved without one.
    pub at: Vec2,
    pub screen: Option<i32>,
    /// `MotionEvent.getButtonState()`.
    pub buttons: i32,
    /// `AXIS_HSCROLL` and `AXIS_VSCROLL`, in wheel notches.
    pub scroll: Vec2,
    pub pen: Option<Pen>,
}

/// How a pen is held.
#[derive(Debug, Clone, Copy)]
pub struct Pen {
    pub eraser: bool,
    /// From 0 to 1.
    pub pressure: f32,
    /// How far its upper end leans to the right and down, in degrees.
    pub tilt: Vec2,
    /// When that was, in milliseconds of the monotonic clock.
    pub time: u32,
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
    mut env: JNIEnv,
    _class: JClass,
    display: jint,
    name: JString,
    is_wireless: jboolean,
    surface: JObject,
    width: jint,
    height: jint,
    density_dpi: jint,
    refresh_rate: jfloat,
) {
    let window = unsafe { NativeWindow::from_surface(env.get_raw(), surface.as_raw()) };
    log::info!("External display {display}: {width}x{height} at {density_dpi} dpi");
    let Some(window) = window else { return };
    let name = env.get_string(&name).map(String::from).unwrap_or_default();
    change_surfaces(|surfaces| {
        // Two of the same monitor.
        let is_taken = |name: &String| {
            let mut others = surfaces.iter().filter(|(id, _)| **id != display);
            others.any(|(_, it)| it.name == *name)
        };
        let names = (2..).map(|number| format!("{name} {number}"));
        let mut names = iter::once(name.clone()).chain(names);
        let name = names.find(|it| !is_taken(it));
        let surface = ExternalSurface {
            name: name.unwrap_or_default(),
            is_wireless: is_wireless == JNI_TRUE,
            window,
            size: (width, height),
            density_dpi,
            frame_time: Duration::from_secs_f32(1.0 / refresh_rate.max(1.0)),
        };
        surfaces.insert(display, surface);
    });
}

/// The surface must not be drawn to once this returns.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_ExternalDisplay_nativeSurfaceDestroyed(
    _env: JNIEnv,
    _class: JClass,
    display: jint,
) {
    log::info!("External display {display}: surface destroyed");
    change_surfaces(|surfaces| {
        surfaces.remove(&display);
    });
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_ExternalDisplay_nativeOnPointer(
    _env: JNIEnv,
    _class: JClass,
    display: jint,
    x: jfloat,
    y: jfloat,
    buttons: jint,
    scroll_x: jfloat,
    scroll_y: jfloat,
) {
    send_event(AppUserEvent::ExternalPointer(PointerEvent {
        at: vec2(x, y),
        screen: (display >= 0).then_some(display),
        buttons,
        scroll: vec2(scroll_x, scroll_y),
        pen: None,
    }));
}

/// A key from the Android keyboard, or one that reached another window than the desktop's. Returns
/// whether it isn't Android's.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_TrackpadControls_nativeOnKey(
    _env: JNIEnv,
    _class: JClass,
    device: jint,
    down: jboolean,
    repeats: jboolean,
    key_code: jint,
    scan_code: jint,
    time: jlong,
) -> jboolean {
    let (key, pressed) = (Keycode::from(key_code as u32), down == JNI_TRUE);
    if is_for_android(key) {
        // It may change the volume, and we show it.
        system::refresh();
        return JNI_FALSE;
    }
    // Android's prompt is on the phone, but the monitor may still have the focus.
    if device_lock::is_open() {
        return JNI_TRUE;
    }
    // Apps on the desktop repeat held keys themselves.
    if repeats == JNI_TRUE || controllers::on_key(device, key, pressed) {
        return JNI_TRUE;
    }
    if let Some(scancode) = scancode(key, scan_code) {
        if is_new_key(scan_code, pressed, time) {
            send_event(AppUserEvent::Key { scancode, pressed });
        }
    }
    JNI_TRUE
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
