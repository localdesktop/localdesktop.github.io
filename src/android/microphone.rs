//! Android's microphone, which PulseAudio reads from a FIFO as long as a Linux program records:
//! see `Microphone.java`.

use std::{fs, thread, time::Duration};

use android_activity::AndroidApp;
use jni::{objects::JClass, sys::jboolean, JNIEnv};
use rustix::{
    fs::{open, Mode, OFlags},
    param::page_size,
    pipe::fcntl_setpipe_size,
};

use super::{camera, desktop::shell::in_use, utils::ndk::call_java};
use crate::core::config::arch_fs_root;

/// Before PulseAudio starts, which makes the FIFO itself and fails if there is one.
pub fn start(android_app: &AndroidApp) {
    let path = format!("{}/tmp/localdesktop-microphone", arch_fs_root());
    let _ = fs::remove_file(&path);
    let android_app = android_app.clone();
    thread::spawn(move || {
        for _ in 0..300 {
            thread::sleep(Duration::from_millis(100));
            let flags = OFlags::WRONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
            let Ok(fifo) = open(&*path, flags, Mode::empty()) else {
                continue;
            };
            // What a program gets first is as old as the pipe is long.
            if let Err(error) = fcntl_setpipe_size(&fifo, 2 * page_size()) {
                log::warn!("The microphone is late: {error}");
            }
            return call_java(&android_app, "Microphone", "start", |env| {
                Ok(vec![env.new_string(path)?.into()])
            });
        }
        log::error!("PulseAudio has no microphone");
    });
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_Microphone_nativeMayRecord(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    camera::is_visible().into()
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_Microphone_nativeOnUse(
    _env: JNIEnv,
    _class: JClass,
    on: jboolean,
) {
    in_use::set("Microphone", on != 0);
}
