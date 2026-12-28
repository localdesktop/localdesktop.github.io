//! The apps of Android, to search and start like those of Linux.

use std::{
    fs,
    sync::{Arc, Mutex, PoisonError},
    thread,
};

use android_activity::AndroidApp;

use super::{entries::Entry, shell::Shared};
use crate::{
    android::{
        app::event_loop::{send_event, AppUserEvent},
        utils::ndk::{ask_java, call_java},
    },
    core::config::arch_fs_root,
};

/// Before the name of its activity, in the id of such an app.
pub const PREFIX: &str = "android:";

static APPS: Mutex<Vec<Arc<Entry>>> = Mutex::new(Vec::new());

/// Sorted by name.
pub fn all() -> Vec<Arc<Entry>> {
    APPS.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Read them again, on a thread, or have none if the settings say so. `AppUserEvent::Bridges` tells
/// when that is done.
pub fn refresh(shared: &Shared) {
    if !shared.settings.android_apps {
        APPS.lock().unwrap_or_else(PoisonError::into_inner).clear();
        return send_event(AppUserEvent::Bridges);
    }
    let android_app = shared.android_app.clone();
    thread::spawn(move || {
        let pictures = format!("{}/var/cache/localdesktop-android", arch_fs_root());
        if let Err(error) = fs::create_dir_all(&pictures) {
            return log::warn!("Failed to keep the pictures of apps: {error}");
        }
        let list = ask_java(&android_app, "AndroidApps", "list", |env| {
            Ok(vec![env.new_string(&pictures)?.into()])
        });
        let list = list.unwrap_or_default();
        let list: Vec<_> = list.split('\0').collect();
        let apps = list.chunks_exact(3);
        let apps = apps.map(|it| Entry::android(format!("{PREFIX}{}", it[0]), it[1], it[2]));
        let mut apps: Vec<_> = apps.map(Arc::new).collect();
        apps.sort_by_key(|it| it.name.to_lowercase());
        *APPS.lock().unwrap_or_else(PoisonError::into_inner) = apps;
        send_event(AppUserEvent::Bridges);
    });
}

/// On the phone, or next to us if there is room.
pub fn start(android_app: &AndroidApp, activity: &str) {
    call_java(android_app, "AndroidApps", "start", |env| {
        Ok(vec![env.new_string(activity)?.into()])
    });
}
