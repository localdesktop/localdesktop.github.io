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
    pub permission_all_files_access: bool,
}

static APPLICATION_CONTEXT: OnceLock<ApplicationContext> = OnceLock::new();

impl ApplicationContext {
    pub fn build(android_app: &AndroidApp) {
        let data_dir = android_app
            .internal_data_path()
            .expect("Failed to get the folder of our files");
        init_arch_fs_root(&data_dir);
        let context = with_activity(android_app, |env, activity| {
            let signature = "()Landroid/content/pm/ApplicationInfo;";
            let info = env.call_method(activity, "getApplicationInfo", signature, &[])?;
            let libraries = env.get_field(info.l()?, "nativeLibraryDir", "Ljava/lang/String;")?;
            // `MANAGE_EXTERNAL_STORAGE`, which there is since Android 11:
            // https://developer.android.com/training/data-storage/manage-all-files
            let (class, method) = ("android/os/Environment", "isExternalStorageManager");
            let permission_all_files_access = AndroidApp::sdk_version() >= 30
                && env.call_static_method(class, method, "()Z", &[])?.z()?;
            Ok(Self {
                data_dir,
                native_library_dir: string(env, libraries.l()?)?.into(),
                permission_all_files_access,
            })
        })
        .expect("Failed to read what Android knows about the app");
        log::info!("ApplicationContext initialized: {context:?}");
        let _ = APPLICATION_CONTEXT.set(context);
    }
}

/// `ApplicationContext::build` must have run, which `android_main` does first.
pub fn get_application_context() -> &'static ApplicationContext {
    APPLICATION_CONTEXT
        .get()
        .expect("ApplicationContext is not initialized")
}
