use std::sync::{
    atomic::{AtomicBool, Ordering},
    Once,
};

use jni::{
    objects::JObject,
    sys::{jboolean, jint, JNI_FALSE, JNI_TRUE},
    JNIEnv,
};

use super::{
    app::event_loop::{send_event, AppUserEvent},
    external_display::with_surface,
    utils::ndk::call_java,
};
use android_activity::AndroidApp;

/// Whether the desktop is there to type into.
static RUNTIME_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Whether it has the phone's focus, and not another app next to it.
static FOCUSED: AtomicBool = AtomicBool::new(false);

const ACTION_DOWN: jint = 0;
const ACTION_UP: jint = 1;

const KEYCODE_VOLUME_UP: jint = 24;
const KEYCODE_VOLUME_DOWN: jint = 25;
const KEYCODE_POWER: jint = 26;

/// Asks once, with a physical keyboard attached, whether to turn on the keyboard service.
pub fn show_keyboard_shortcuts_prompt(android_app: &AndroidApp) {
    static PROMPT: Once = Once::new();
    PROMPT.call_once(|| {
        call_java(
            android_app,
            "KeyboardShortcutsPrompt",
            "showIfNeeded",
            |_| Ok(vec![]),
        );
    });
}

pub fn set_runtime_active(active: bool) {
    RUNTIME_ACTIVE.store(active, Ordering::Relaxed);
}

pub fn set_focused(focused: bool) {
    FOCUSED.store(focused, Ordering::Relaxed);
}

/// With the desktop on an external display, that has the focus, or the trackpad's buttons do.
fn takes_keys() -> bool {
    RUNTIME_ACTIVE.load(Ordering::Relaxed)
        && (FOCUSED.load(Ordering::Relaxed) || with_surface(|surface| surface.is_some()))
}

fn should_ignore_keycode(key_code: jint) -> bool {
    matches!(
        key_code,
        KEYCODE_VOLUME_UP | KEYCODE_VOLUME_DOWN | KEYCODE_POWER
    )
}

fn enqueue_key_event(action: jint, key_code: jint, scan_code: jint) -> bool {
    if should_ignore_keycode(key_code) {
        return false;
    }

    let pressed = match action {
        ACTION_DOWN => true,
        ACTION_UP => false,
        _ => return false,
    };

    if scan_code <= 0 || !takes_keys() {
        return false;
    }

    send_event(AppUserEvent::Key {
        scancode: scan_code as u32,
        pressed,
    });
    true
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_KeyboardAccessibilityService_nativeOnKeyEvent(
    _env: JNIEnv,
    _service: JObject,
    action: jint,
    key_code: jint,
    scan_code: jint,
) -> jboolean {
    if enqueue_key_event(action, key_code, scan_code) {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}
