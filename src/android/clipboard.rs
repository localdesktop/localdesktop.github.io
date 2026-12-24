//! Shares what is copied, text and pictures, with Android's own clipboard, and what is dragged.

use std::{
    fs::{self, File},
    hash::{DefaultHasher, Hasher},
    os::fd::{FromRawFd, OwnedFd},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    thread,
};

use android_activity::AndroidApp;
use egui::{pos2, Pos2};
use jni::{
    objects::{JByteArray, JClass, JIntArray, JString},
    sys::{jboolean, jfloat, jint, jlong},
    JNIEnv,
};

use super::{
    app::event_loop::{send_event, AppUserEvent},
    desktop::{for_android, paths, Received, Selection, URI_LIST},
    utils::{application_context::get_application_context, ndk::call_java},
};

/// Android doesn't take much more than this between apps.
pub const MAX_TEXT: usize = 512 * 1024;
const MAX_PICTURE: usize = 32 * 1024 * 1024;
pub const PICTURES: [&str; 5] = [
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/gif",
    "image/bmp",
];

/// The hash of what both sides have, so that it doesn't bounce back.
static SHARED: AtomicU64 = AtomicU64::new(0);

/// Returns whether that is new.
fn share(content: &[u8]) -> bool {
    let mut hasher = DefaultHasher::new();
    hasher.write(content);
    let hash = hasher.finish();
    SHARED.swap(hash, Ordering::Relaxed) != hash
}

/// Put what was copied in Linux on Android's clipboard.
pub fn copy(android_app: &AndroidApp, selection: &Selection) {
    if selection.has("x-kde-passwordManagerHint") {
        return;
    }
    let android_app = android_app.clone();
    let source = selection.clone();
    if let Some(text) = selection.text_type() {
        selection.read(text, MAX_TEXT, move |content| {
            let text = String::from_utf8(content).unwrap_or_default();
            if text.is_empty() {
                return;
            }
            source.keep(text.clone().into());
            if share(text.as_bytes()) {
                call_java(&android_app, "ClipboardProvider", "copyText", |env| {
                    Ok(vec![env.new_string(&text)?.into()])
                });
            }
        });
    } else if let Some(picture) = PICTURES.iter().find(|it| selection.has(it)) {
        selection.read(picture.to_string(), MAX_PICTURE, move |content| {
            if content.is_empty() {
                return;
            }
            source.keep(Selection::Ours(
                vec![picture.to_string()],
                content.clone().into(),
            ));
            if !share(&content) {
                return;
            }
            // `ClipboardProvider` hands it to other apps from there.
            let name = picture.replace("image/", "clipboard.");
            let file = get_application_context().data_dir.join(name);
            if let Err(error) = fs::write(&file, &content) {
                return log::error!("Failed to copy a picture: {error}");
            }
            call_java(&android_app, "ClipboardProvider", "copyPicture", |env| {
                Ok(vec![env.new_string(file.to_string_lossy())?.into()])
            });
        });
    }
}

/// Fetch what was copied in Android, which only lets the app with the focus do that.
pub fn paste(android_app: &AndroidApp) {
    let android_app = android_app.clone();
    thread::spawn(move || {
        call_java(&android_app, "ClipboardProvider", "paste", |_| {
            Ok(vec![(MAX_PICTURE as i32).into()])
        });
    });
}

/// `mime_type` is null for text.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_ClipboardProvider_nativeOnPaste(
    mut env: JNIEnv,
    _class: JClass,
    mime_type: JString,
    content: JByteArray,
) {
    let Ok(content) = env.convert_byte_array(content) else {
        return;
    };
    if content.is_empty() || !share(&content) {
        return;
    }
    let selection = match env.get_string(&mime_type) {
        Ok(mime_type) => Selection::Ours(vec![mime_type.into()], content.into()),
        Err(_) => String::from_utf8_lossy(&content).into_owned().into(),
    };
    send_event(AppUserEvent::Copied(selection));
}

/// What Android drags over our window, or away from it.
#[derive(Clone, Debug)]
pub enum AndroidDrag {
    /// In pixels, and whether it may be text.
    Over(Pos2, bool),
    Left,
    /// Files, or else text.
    Dropped(Option<Received>, String),
    /// Whether somebody took it.
    Ended(bool),
}

/// Let Android drag it on, to other apps.
pub fn drag(android_app: &AndroidApp, what: &Selection, mime_type: String) {
    let android_app = android_app.clone();
    let are_files = mime_type == URI_LIST;
    what.read(mime_type, MAX_TEXT, move |content| {
        let paths = if are_files { paths(&content) } else { vec![] };
        let files = for_android(&paths);
        // That of a web page is just an address.
        let text = match paths[..] {
            [] => String::from_utf8_lossy(&content).into_owned(),
            _ => String::new(),
        };
        if files.is_empty() && text.is_empty() {
            return send_event(AppUserEvent::Dragged(AndroidDrag::Ended(false)));
        }
        call_java(&android_app, "ClipboardProvider", "drag", |env| {
            Ok(vec![
                env.new_string(files)?.into(),
                env.new_string(text)?.into(),
            ])
        });
    });
}

/// `action` is one of `DragEvent`.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_ClipboardProvider_nativeOnDrag(
    _env: JNIEnv,
    _class: JClass,
    action: jint,
    x: jfloat,
    y: jfloat,
    flag: jboolean,
) {
    send_event(AppUserEvent::Dragged(match action {
        2 => AndroidDrag::Over(pos2(x, y), flag != 0),
        4 => AndroidDrag::Ended(flag != 0),
        6 => AndroidDrag::Left,
        _ => return,
    }));
}

/// `text` is null for files. Returns where `nativeOnOpened` puts those.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_ClipboardProvider_nativeOnDrop(
    mut env: JNIEnv,
    _class: JClass,
    text: JString,
) -> jlong {
    let files = Received::default();
    let dropped = match env.get_string(&text) {
        Ok(text) => AndroidDrag::Dropped(None, text.into()),
        Err(_) => AndroidDrag::Dropped(Some(files.clone()), String::new()),
    };
    send_event(AppUserEvent::Dragged(dropped));
    Arc::into_raw(files) as jlong
}

/// The files have their names in the same order. Without names nobody will bring any.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_ClipboardProvider_nativeOnOpened(
    mut env: JNIEnv,
    _class: JClass,
    received: jlong,
    names: JString,
    files: JIntArray,
) {
    if received == 0 {
        return;
    }
    let received = unsafe { Received::from_raw(received as *const _) };
    let Ok(names) = env.get_string(&names).map(String::from) else {
        return;
    };
    let mut descriptors = vec![0; env.get_array_length(&files).unwrap_or(0) as usize];
    let _ = env.get_int_array_region(&files, 0, &mut descriptors);
    let files = descriptors
        .into_iter()
        .map(|it| File::from(unsafe { OwnedFd::from_raw_fd(it) }));
    let _ = received.set(names.split('\0').map(Into::into).zip(files).collect());
}
