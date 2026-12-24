//! The choice of the desktop in "Additional settings in the app" in Android's App info
//! (`SettingsActivity`).

use crate::{
    android::proot::{
        account,
        desktops::{self, DESKTOPS},
    },
    core::config::init_arch_fs_root,
};
use jni::{
    objects::{JClass, JString},
    sys::jint,
    JNIEnv,
};
use std::path::Path;

/// The names of the desktops, one per line, or nothing while setup asks for one. Called before the
/// other two.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_SettingsActivity_nativeDesktops<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    files_dir: JString,
) -> JString<'a> {
    if let Ok(files_dir) = env.get_string(&files_dir) {
        init_arch_fs_root(Path::new(&String::from(files_dir)));
    }
    let names: Vec<_> = DESKTOPS.iter().map(|it| it.name).collect();
    let names = account::current().map(|_| names.join("\n"));
    env.new_string(names.unwrap_or_default())
        .unwrap_or_default()
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_SettingsActivity_nativeChosenDesktop(
    _env: JNIEnv,
    _class: JClass,
) -> jint {
    let chosen = desktops::chosen().id;
    DESKTOPS.iter().position(|it| it.id == chosen).unwrap_or(0) as jint
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_SettingsActivity_nativeChooseDesktop(
    _env: JNIEnv,
    _class: JClass,
    index: jint,
) {
    if let Err(error) = desktops::choose(DESKTOPS[index as usize].id) {
        log::error!("Failed to save the desktop: {error}");
    }
}
