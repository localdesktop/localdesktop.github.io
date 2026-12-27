//! The files of Linux in Android's file picker, for all apps. The desktop may not be running.

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

use jni::{
    objects::{JClass, JString},
    sys::jboolean,
    JNIEnv,
};

use super::linux::{is_hidden, Linux};
use crate::core::config::{arch_fs_root, init_arch_fs_root};

/// Nothing before there is a user.
fn linux() -> Option<&'static Linux> {
    static LINUX: OnceLock<Linux> = OnceLock::new();
    LINUX.get().or_else(|| {
        let linux = Linux::new()?;
        Some(LINUX.get_or_init(|| linux))
    })
}

/// Where the content is on Android. Other apps get at Android's own files without us.
fn host(path: &Path) -> Option<PathBuf> {
    let host = linux()?.content(path);
    let hidden = path.iter().any(|it| is_hidden(&it.to_string_lossy()));
    (!hidden && host.starts_with(arch_fs_root())).then_some(host)
}

fn create(folder: &Path, name: &str, is_folder: bool) -> Option<PathBuf> {
    let linux = linux()?;
    let path = linux.free(&folder.join(Path::new(name).file_name()?));
    let made = linux.create(&host(&path)?, is_folder);
    made.inspect_err(|error| log::warn!("Failed to create {path:?}: {error}"))
        .ok()?;
    Some(path)
}

fn answer<'a>(env: &mut JNIEnv<'a>, path: Option<PathBuf>) -> JString<'a> {
    let path = path.and_then(|it| env.new_string(it.to_string_lossy()).ok());
    path.unwrap_or_default()
}

fn text(env: &mut JNIEnv, text: &JString) -> String {
    env.get_string(text).map(Into::into).unwrap_or_default()
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_LinuxFiles_nativeStart(
    mut env: JNIEnv,
    _class: JClass,
    files_dir: JString,
) {
    init_arch_fs_root(Path::new(&text(&mut env, &files_dir)));
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_LinuxFiles_nativeHome<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
) -> JString<'a> {
    let home = linux().map(|it| it.home.clone());
    answer(&mut env, home)
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_LinuxFiles_nativeHost<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    path: JString,
) -> JString<'a> {
    let path = text(&mut env, &path);
    answer(&mut env, host(Path::new(&path)))
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_LinuxFiles_nativeCreate<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    folder: JString,
    name: JString,
    is_folder: jboolean,
) -> JString<'a> {
    let (folder, name) = (text(&mut env, &folder), text(&mut env, &name));
    let path = create(Path::new(&folder), &name, is_folder != 0);
    answer(&mut env, path)
}
