use jni::{
    objects::{JClass, JObject},
    sys::jobject,
    JNIEnv,
};
use winit::platform::android::activity::AndroidApp;

/// Shows the setup progress or unsupported-device WebView popup on the activity's main UI thread.
pub fn show_webview_popup(env: &mut JNIEnv, android_app: &AndroidApp, url: &str) {
    with_setup_webview(env, android_app, |env, class, activity| {
        let url = env.new_string(url)?;
        env.call_static_method(
            class,
            "show",
            "(Landroid/app/Activity;Ljava/lang/String;)V",
            &[activity.into(), (&url).into()],
        )?;
        Ok(())
    });
}

/// Closes the setup screen once the desktop takes over.
pub fn hide_webview_popup(env: &mut JNIEnv, android_app: &AndroidApp) {
    with_setup_webview(env, android_app, |env, class, activity| {
        env.call_static_method(class, "hide", "(Landroid/app/Activity;)V", &[activity.into()])?;
        Ok(())
    });
}

fn with_setup_webview(
    env: &mut JNIEnv,
    android_app: &AndroidApp,
    call: impl FnOnce(&mut JNIEnv, &JClass, &JObject) -> jni::errors::Result<()>,
) {
    let activity = unsafe { JObject::from_raw(android_app.activity_as_ptr() as jobject) };
    let result = (|| -> jni::errors::Result<()> {
        let loader = env
            .call_method(
                &activity,
                "getClassLoader",
                "()Ljava/lang/ClassLoader;",
                &[],
            )?
            .l()?;
        let name = env.new_string("io.github.localdesktop.SetupWebView")?;
        let class = env
            .call_method(
                &loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[(&name).into()],
            )?
            .l()?;
        call(env, &JClass::from(class), &activity)
    })();
    if let Err(error) = result {
        log::error!("Failed to reach the setup WebView: {error}");
        let _ = env.exception_clear();
    }
}
