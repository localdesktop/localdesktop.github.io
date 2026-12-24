//! What other apps of Android share with us, or open with us.

use std::sync::{Arc, Mutex, PoisonError};

use jni::{
    objects::{JObject, JString},
    sys::{jboolean, jint, jlong},
    JNIEnv,
};

use super::{
    app::event_loop::{send_event, AppUserEvent},
    desktop::Received,
};

pub enum Share {
    /// And whether to open them.
    Files(Received, bool),
    /// It is on Android's clipboard too.
    Text(String),
}

/// They may come before there is a desktop, or while Linux is still installed.
static SHARES: Mutex<Vec<Share>> = Mutex::new(Vec::new());

pub fn take() -> Vec<Share> {
    std::mem::take(&mut SHARES.lock().unwrap_or_else(PoisonError::into_inner))
}

/// `text` is null for files. Returns where `nativeOnOpened` puts those.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_BridgeActivity_nativeOnShared(
    mut env: JNIEnv,
    _activity: JObject,
    text: JString,
    opens: jboolean,
) -> jlong {
    let files = Received::default();
    let (share, receives) = match env.get_string(&text) {
        Ok(text) => (Share::Text(text.into()), 0),
        Err(_) => {
            let share = Share::Files(files.clone(), opens != 0);
            (share, Arc::into_raw(files) as jlong)
        }
    };
    let shares = SHARES.lock();
    shares.unwrap_or_else(PoisonError::into_inner).push(share);
    send_event(AppUserEvent::Shared);
    receives
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_BridgeActivity_nativeOnNotice(
    _env: JNIEnv,
    _activity: JObject,
    id: jint,
) {
    send_event(AppUserEvent::Notice(id as u32));
}
