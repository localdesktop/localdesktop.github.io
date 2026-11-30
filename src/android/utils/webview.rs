use jni::{
    objects::{JClass, JObject},
    sys::jobject,
    JNIEnv,
};
use winit::platform::android::activity::AndroidApp;

/// Shows the setup progress or unsupported-device WebView popup on the activity's main UI thread.
pub fn show_webview_popup(env: &mut JNIEnv, android_app: &AndroidApp, url: &str) {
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
        let url = env.new_string(url)?;
        env.call_static_method(
            JClass::from(class),
            "show",
            "(Landroid/app/Activity;Ljava/lang/String;)V",
            &[(&activity).into(), (&url).into()],
        )?;
        Ok(())
    })();
    if let Err(error) = result {
        log::error!("Failed to show WebView popup: {error}");
        let _ = env.exception_clear();
    }
}
