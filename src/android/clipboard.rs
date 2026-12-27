//! Shares what is copied with Android's own clipboard, and what is dragged.

use std::{
    fs::{self, File},
    os::fd::{FromRawFd, OwnedFd},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::channel,
        Arc, Mutex, PoisonError,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use android_activity::AndroidApp;
use egui::{pos2, Context, Pos2};
use jni::{
    objects::{JClass, JIntArray, JObjectArray, JString},
    sys::{jboolean, jfloat, jint, jlong},
    JNIEnv,
};

use super::{
    app::event_loop::{send_event, AppUserEvent},
    desktop::{
        for_android, mime_types, paths, receive, Content, CopiedPicture, Received, Selection, HTML,
        URI_LIST,
    },
    utils::{
        application_context::get_application_context,
        ndk::{call_java, java_class, string, with_activity},
    },
};

/// Android doesn't take much more than this between apps.
pub const MAX_TEXT: usize = 512 * 1024;
/// Of what is copied in Linux, in each of its forms.
pub const MAX_CONTENT: usize = 32 * 1024 * 1024;
pub const PICTURES: [&str; 5] = [
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/gif",
    "image/bmp",
];
/// Where files from Android are, for as long as they may be pasted, in the user's home.
pub const FILES: &str = ".cache/clipboard";
/// How long an Android app may take to hand over what was copied, or the next part of a file.
const PATIENCE: Duration = Duration::from_secs(10);

/// How often something was copied here, so that the last one stays on Android's clipboard.
static COPIED: AtomicU64 = AtomicU64::new(0);
static SHARING: Mutex<()> = Mutex::new(());

/// Find out what was copied here, and put it on Android's clipboard.
pub fn copy(android_app: &AndroidApp, selection: Option<&Selection>) {
    let android_app = android_app.clone();
    let number = COPIED.fetch_add(1, Ordering::Relaxed) + 1;
    let share = move |content: &Content| {
        let _turn = SHARING.lock();
        if COPIED.load(Ordering::Relaxed) == number {
            share(&android_app, content);
        }
    };
    let Some(selection) = selection.cloned() else {
        thread::spawn(move || share(&Content::default()));
        return;
    };
    selection.clone().content(move |content| {
        send_event(AppUserEvent::Known(selection, content.clone()));
        if !content.is_empty() {
            share(&content);
        }
    });
}

/// Empty content takes away what we shared before.
fn share(android_app: &AndroidApp, content: &Content) {
    let mut files = for_android(&content.files);
    let is_short = |text: &&String| text.len() <= MAX_TEXT;
    let text = Some(&content.text).filter(is_short);
    let room = MAX_TEXT - text.map_or(0, String::len);
    let html = Some(&content.html).filter(|it| it.len() <= room);
    if let (Some(picture), true) = (&content.picture, files.is_empty()) {
        // `ClipboardProvider` hands it to other apps from there.
        let name = picture.mime_type.replace("image/", "clipboard.");
        let file = get_application_context().data_dir.join(name);
        if let Err(error) = fs::write(&file, &picture.data) {
            return log::error!("Failed to copy a picture: {error}");
        }
        files = file.to_string_lossy().into_owned();
    }
    let nothing = files.is_empty() && text.is_none_or(String::is_empty);
    if nothing && !content.is_empty() {
        return log::warn!("Android can't take what was copied");
    }
    call_java(android_app, "ClipboardProvider", "copy", |env| {
        Ok(vec![
            env.new_string(files)?.into(),
            env.new_string(text.map_or("", String::as_str))?.into(),
            env.new_string(html.map_or("", String::as_str))?.into(),
            content.secret.into(),
        ])
    });
}

/// Find out if there is something new on Android's clipboard. Only the app with the focus may.
pub fn look(android_app: &AndroidApp) {
    let android_app = android_app.clone();
    thread::spawn(move || call_java(&android_app, "ClipboardProvider", "look", |_| Ok(vec![])));
}

/// `types` is null if nothing is there.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_ClipboardProvider_nativeOnLook(
    mut env: JNIEnv,
    _class: JClass,
    types: JString,
    secret: jboolean,
) {
    let types = env.get_string(&types).map(String::from).ok();
    send_event(AppUserEvent::Copied(types, secret != 0));
}

/// What was copied in Android. It tells the user when we read that, so this waits until it is
/// pasted.
#[derive(Debug)]
pub struct AndroidClip {
    android_app: AndroidApp,
    ctx: Context,
    /// As Linux calls them.
    pub mime_types: Vec<String>,
    /// If it has one that Linux apps know.
    picture: Option<&'static str>,
    pub secret: bool,
    content: Mutex<Option<Arc<Content>>>,
}

impl AndroidClip {
    /// `types` are Android's, with null characters in between.
    pub fn new(android_app: AndroidApp, ctx: Context, types: &str, secret: bool) -> Self {
        let types: Vec<_> = types.split('\0').collect();
        let picture = PICTURES.into_iter().find(|it| types.contains(it));
        let html = types.contains(&HTML);
        let text = picture.is_none() || html || types.contains(&"text/plain");
        // Everything else is a link.
        let files = types.iter().any(|it| !matches!(*it, HTML | "text/plain"));
        Self {
            android_app,
            ctx,
            mime_types: mime_types(files, picture, html, text, secret),
            picture,
            secret,
            content: Mutex::default(),
        }
    }

    /// Ask Android, the first time. Empty if that takes too long or isn't allowed.
    pub fn read(self: &Arc<Self>) -> Arc<Content> {
        let mut known = self.content.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(content) = &*known {
            return content.clone();
        }
        let content = Arc::new(self.ask().unwrap_or_default());
        if !content.is_empty() {
            *known = Some(content.clone());
            let selection = Selection::Android(self.clone());
            send_event(AppUserEvent::Known(selection, content.clone()));
        }
        content
    }

    fn ask(&self) -> Option<Content> {
        let (sender, answer) = channel();
        let android_app = self.android_app.clone();
        thread::spawn(move || sender.send(read(&android_app)));
        let (text, html, files) = answer.recv_timeout(PATIENCE).ok()??;
        let mut content = Content::from(text);
        if !html.is_empty() {
            // Some apps would take it for Latin-1.
            let charset = "<meta http-equiv=\"content-type\" content=\"text/html; charset=utf-8\">";
            content.html = format!("{charset}{html}");
        }
        if !files.is_empty() {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            let folder = format!("{FILES}/{}", now.as_millis());
            let files = Received::new(files.into());
            let files = receive(&self.ctx, files, &folder)?.finish(PATIENCE);
            let picture = self.picture.filter(|_| files.len() == 1);
            let picture = picture.and_then(|mime_type| {
                let file = for_android(&files);
                let size = fs::metadata(&file).ok()?.len();
                let data = (size <= MAX_CONTENT as u64).then(|| fs::read(file).ok())??;
                Some(CopiedPicture {
                    mime_type: mime_type.into(),
                    data: data.into(),
                })
            });
            content = Content {
                html: content.html,
                picture,
                ..files[..].into()
            };
        }
        content.secret = self.secret;
        Some(content)
    }
}

/// Text, HTML and files.
type Clip = (String, String, Vec<(String, File)>);

fn read(android_app: &AndroidApp) -> Option<Clip> {
    with_activity(android_app, |env, activity| {
        let class = java_class(env, activity, "ClipboardProvider")?;
        let signature = "(Landroid/app/Activity;)[Ljava/lang/Object;";
        let clip = env.call_static_method(class, "read", signature, &[activity.into()])?;
        let clip = JObjectArray::from(clip.l()?);
        let mut part = |index| env.get_object_array_element(&clip, index);
        let [text, html, names, files] = [part(0)?, part(1)?, part(2)?, part(3)?];
        Ok((
            string(env, text)?,
            string(env, html)?,
            opened(env, names.into(), files.into()),
        ))
    })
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

/// The files have their names in the same order.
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
    // Without names nobody will bring any.
    if !names.is_null() {
        let _ = received.set(opened(&mut env, names, files));
    }
}

/// Descriptors of files that Java opened.
fn opened(env: &mut JNIEnv, names: JString, files: JIntArray) -> Vec<(String, File)> {
    let mut descriptors = vec![0; env.get_array_length(&files).unwrap_or(0) as usize];
    let _ = env.get_int_array_region(&files, 0, &mut descriptors);
    let names = env.get_string(&names).map_or(String::new(), String::from);
    let files = names.split('\0').zip(descriptors);
    files
        .filter(|(_, file)| *file >= 0)
        .map(|(name, it)| (name.into(), unsafe { OwnedFd::from_raw_fd(it) }.into()))
        .collect()
}
