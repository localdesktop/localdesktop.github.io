use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, PoisonError,
    },
};

use jni::{
    objects::JObject,
    sys::{jboolean, jint, jlong, JNI_FALSE, JNI_TRUE},
    JNIEnv,
};

use super::{
    app::event_loop::{send_event, AppUserEvent},
    controllers,
    desktop::dbus::players::takes_media_keys,
    device_lock,
    external_display::with_surfaces,
};
use android_activity::input::Keycode;

/// Whether the desktop is there to type into.
static RUNTIME_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Whether it has the phone's focus, and not another app next to it.
static FOCUSED: AtomicBool = AtomicBool::new(false);

const ACTION_DOWN: jint = 0;
const ACTION_UP: jint = 1;

pub fn set_runtime_active(active: bool) {
    RUNTIME_ACTIVE.store(active, Ordering::Relaxed);
}

pub fn set_focused(focused: bool) {
    FOCUSED.store(focused, Ordering::Relaxed);
}

/// With the desktop on an external display, that has the focus, or the trackpad's buttons do.
fn takes_keys() -> bool {
    RUNTIME_ACTIVE.load(Ordering::Relaxed)
        && !device_lock::is_open()
        && (FOCUSED.load(Ordering::Relaxed) || with_surfaces(|it| !it.is_empty()))
}

/// Android gives a key to the app's window too when the keyboard service takes half a second to
/// answer, so only the first of the two counts. `time` is that of the event, in milliseconds.
pub fn is_new_key(scan_code: i32, pressed: bool, time: i64) -> bool {
    static SEEN: Mutex<VecDeque<(i32, bool, i64)>> = Mutex::new(VecDeque::new());
    // Not from a keyboard, so not from the service either.
    if scan_code <= 0 {
        return true;
    }
    let key = (scan_code, pressed, time);
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    if seen.contains(&key) {
        return false;
    }
    seen.push_back(key);
    if seen.len() > 200 {
        seen.pop_front();
    }
    true
}

pub fn is_for_android(key: Keycode) -> bool {
    use Keycode::*;
    match key {
        VolumeUp | VolumeDown | VolumeMute | BrightnessUp | BrightnessDown | Power => true,
        MediaPlayPause | MediaPlay | MediaPause | MediaStop | MediaNext | MediaPrevious
        | Headsethook => !takes_media_keys(),
        _ => false,
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_KeyboardAccessibilityService_nativeOnKeyEvent(
    _env: JNIEnv,
    _service: JObject,
    device: jint,
    action: jint,
    key_code: jint,
    scan_code: jint,
    time: jlong,
) -> jboolean {
    let key = Keycode::from(key_code as u32);
    if is_for_android(key)
        || !matches!(action, ACTION_DOWN | ACTION_UP)
        || scan_code <= 0
        || !takes_keys()
    {
        return JNI_FALSE;
    }
    let pressed = action == ACTION_DOWN;
    if controllers::on_key(device, key, pressed) {
        return JNI_TRUE;
    }
    if is_new_key(scan_code, pressed, time) {
        send_event(AppUserEvent::Key {
            scancode: scan_code as u32,
            pressed,
        });
    }
    JNI_TRUE
}
