use crate::{
    android::utils::ndk::{string, with_activity},
    core::config::init_arch_fs_root,
};
use android_activity::AndroidApp;
use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Debug)]
pub struct ApplicationContext {
    pub data_dir: PathBuf,
    pub native_library_dir: PathBuf,
}

static APPLICATION_CONTEXT: OnceLock<ApplicationContext> = OnceLock::new();

impl ApplicationContext {
    pub fn build(android_app: &AndroidApp) {
        let data_dir = android_app
            .internal_data_path()
            .expect("Failed to get the folder of our files");
        let native_library_dir = with_activity(android_app, |env, activity| {
            let signature = "()Landroid/content/pm/ApplicationInfo;";
            let info = env.call_method(activity, "getApplicationInfo", signature, &[])?;
            let libraries = env.get_field(info.l()?, "nativeLibraryDir", "Ljava/lang/String;")?;
            string(env, libraries.l()?)
        })
        .expect("Failed to read what Android knows about the app");
        Self::set(data_dir, native_library_dir.into());
    }

    pub fn set(data_dir: PathBuf, native_library_dir: PathBuf) {
        init_arch_fs_root(&data_dir);
        let context = Self {
            data_dir,
            native_library_dir,
        };
        log::info!("ApplicationContext initialized: {context:?}");
        let _ = APPLICATION_CONTEXT.set(context);
    }
}

/// Set by what each of our processes does first: `android_main` and `SettingsActivity`.
pub fn get_application_context() -> &'static ApplicationContext {
    APPLICATION_CONTEXT
        .get()
        .expect("ApplicationContext is not initialized")
}
