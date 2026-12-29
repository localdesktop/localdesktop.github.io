use android_activity::AndroidApp;
use egui::Color32;
use jni::{
    errors::Result,
    objects::{JClass, JObject, JString, JValue, JValueOwned},
    JNIEnv, JavaVM,
};
use ndk_sys::{AFont, AFontMatcher};
use skrifa::{string::StringId, FontRef, MetadataProvider};
use std::{
    ffi::{c_char, CStr},
    fs,
    panic::Location,
    path::PathBuf,
    ptr::null_mut,
    time::Duration,
};

/// Logical density baseline: 160 dpi is Android's 1x bucket.
pub const BASELINE_DPI: i32 = 160;

/// Use Java, with our activity at hand. `None` if that failed.
#[track_caller]
pub fn with_activity<T>(
    android_app: &AndroidApp,
    use_it: impl FnOnce(&mut JNIEnv, &JObject) -> Result<T>,
) -> Option<T> {
    let vm = unsafe { JavaVM::from_raw(android_app.vm_as_ptr().cast()) };
    let vm = vm.expect("Failed to get JavaVM");
    // A thread that was attached already, such as one of Java's, stays so.
    let mut env = vm.attach_current_thread().expect("Failed to attach thread");
    let activity = unsafe { JObject::from_raw(android_app.activity_as_ptr().cast()) };
    // The main thread stays attached too, so without a frame its objects would never be freed.
    let result = env.with_local_frame(16, |env| use_it(env, &activity));
    if let Err(error) = &result {
        log::warn!("Java failed at {}: {error}", Location::caller());
        // Otherwise the next call would fail, or end a debuggable app.
        let _ = env.exception_clear();
    }
    result.ok()
}

pub fn string(env: &mut JNIEnv, text: JObject) -> Result<String> {
    Ok(env.get_string(&JString::from(text))?.into())
}

/// Load one of our Java classes. `FindClass` only sees Android's own ones on native threads.
pub fn java_class<'local>(
    env: &mut JNIEnv<'local>,
    activity: &JObject,
    name: &str,
) -> Result<JClass<'local>> {
    let loader = env
        .call_method(activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
        .l()?;
    let name = env.new_string(format!("io.github.localdesktop.{name}"))?;
    let class = env.call_method(
        &loader,
        "loadClass",
        "(Ljava/lang/String;)Ljava/lang/Class;",
        &[(&name).into()],
    )?;
    Ok(JClass::from(class.l()?))
}

/// Call `class.method(activity, args...)`, one of our static Java methods. `args` may be ints,
/// longs, booleans and strings.
#[track_caller]
pub fn call_java(
    android_app: &AndroidApp,
    class: &str,
    method: &str,
    args: impl for<'local> FnOnce(&mut JNIEnv<'local>) -> Result<Vec<JValueOwned<'local>>>,
) {
    with_activity(android_app, |env, activity| {
        invoke(env, activity, class, method, "V", args).map(drop)
    });
}

/// The same for a method that returns a string.
#[track_caller]
pub fn ask_java(
    android_app: &AndroidApp,
    class: &str,
    method: &str,
    args: impl for<'local> FnOnce(&mut JNIEnv<'local>) -> Result<Vec<JValueOwned<'local>>>,
) -> Option<String> {
    with_activity(android_app, |env, activity| {
        let answer = invoke(env, activity, class, method, "Ljava/lang/String;", args)?;
        string(env, answer.l()?)
    })
}

fn invoke<'local>(
    env: &mut JNIEnv<'local>,
    activity: &JObject,
    class: &str,
    method: &str,
    returns: &str,
    args: impl FnOnce(&mut JNIEnv<'local>) -> Result<Vec<JValueOwned<'local>>>,
) -> Result<JValueOwned<'local>> {
    let args = args(env)?;
    let mut signature = String::from("(Landroid/app/Activity;");
    for arg in &args {
        signature.push_str(match arg {
            JValueOwned::Int(_) => "I",
            JValueOwned::Long(_) => "J",
            JValueOwned::Bool(_) => "Z",
            _ => "Ljava/lang/String;",
        });
    }
    signature += &format!("){returns}");
    let mut values = vec![JValue::from(activity)];
    values.extend(args.iter().map(|arg| arg.borrow()));
    let class = java_class(env, activity, class)?;
    env.call_static_method(class, method, signature, &values)
}

/// What the user chose in Android's display settings.
pub struct Look {
    pub density_dpi: i32,
    pub font_scale: f32,
    pub is_dark: bool,
    /// Since Android 12.
    pub accent: Option<Color32>,
    /// How much of the app Android's own title bar covers, in pixels.
    pub title_bar: i32,
}

impl Look {
    /// Read from Java. `AndroidApp::config()` comes from `AConfiguration`, which the glue builds
    /// from the asset manager at `onCreate` while density is still unset, so it reports 160 dpi
    /// until the first change. It doesn't know the font scale either.
    pub fn read(android_app: &AndroidApp) -> Self {
        with_activity(android_app, |env, activity| {
            let class = "()Landroid/content/res/Resources;";
            let resources = env.call_method(activity, "getResources", class, &[])?.l()?;
            let class = "()Landroid/content/res/Configuration;";
            let config = env.call_method(&resources, "getConfiguration", class, &[])?;
            let config = config.l()?;
            let name = env.new_string("android:color/system_accent1_600")?;
            let signature = "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I";
            let nothing = JObject::null();
            let args = [(&name).into(), (&nothing).into(), (&nothing).into()];
            let color = env.call_method(&resources, "getIdentifier", signature, &args)?;
            let accent = match color.i()? {
                0 => None,
                id => {
                    let color = env.call_method(&resources, "getColor", "(I)I", &[id.into()])?;
                    let [_, r, g, b] = color.i()?.to_be_bytes();
                    Some(Color32::from_rgb(r, g, b))
                }
            };
            Ok(Self {
                title_bar: title_bar(env, activity)?,
                accent,
                density_dpi: env.get_field(&config, "densityDpi", "I")?.i()?,
                font_scale: env.get_field(&config, "fontScale", "F")?.f()?,
                // `UI_MODE_NIGHT_MASK` and `UI_MODE_NIGHT_YES`
                is_dark: env.get_field(&config, "uiMode", "I")?.i()? & 0x30 == 0x20,
            })
        })
        .unwrap_or(Self {
            density_dpi: BASELINE_DPI,
            font_scale: 1.0,
            is_dark: false,
            accent: None,
            title_bar: 0,
        })
    }
}

fn title_bar(env: &mut JNIEnv, activity: &JObject) -> Result<i32> {
    if AndroidApp::sdk_version() < 30 {
        return Ok(0);
    }
    let window = env.call_method(activity, "getWindow", "()Landroid/view/Window;", &[])?;
    let view = env.call_method(window.l()?, "getDecorView", "()Landroid/view/View;", &[])?;
    let class = "()Landroid/view/WindowInsets;";
    let insets = env.call_method(view.l()?, "getRootWindowInsets", class, &[])?;
    let insets = insets.l()?;
    if insets.is_null() {
        return Ok(0);
    }
    let kinds = "android/view/WindowInsets$Type";
    let kind = env.call_static_method(kinds, "captionBar", "()I", &[])?;
    let class = "(I)Landroid/graphics/Insets;";
    let covered = env.call_method(&insets, "getInsets", class, &[(&kind).into()])?;
    env.get_field(covered.l()?, "top", "I")?.i()
}

/// How far a finger may travel, in pixels, before it scrolls instead of taps, and how long it must
/// stay put for a long press, which the user can choose in Android's accessibility settings.
pub fn touch_limits(android_app: &AndroidApp) -> (f32, Duration) {
    with_activity(android_app, |env, activity| {
        let class = "android/view/ViewConfiguration";
        let signature = "(Landroid/content/Context;)Landroid/view/ViewConfiguration;";
        let config = env.call_static_method(class, "get", signature, &[activity.into()])?;
        let slop = env.call_method(config.l()?, "getScaledTouchSlop", "()I", &[])?;
        let timeout = env.call_static_method(class, "getLongPressTimeout", "()I", &[])?;
        let timeout = Duration::from_millis(timeout.i()?.max(0) as u64);
        Ok((slop.i()? as f32, timeout))
    })
    .unwrap_or((24.0, Duration::from_millis(500)))
}

/// A font of Android.
pub struct SystemFont {
    pub path: PathBuf,
    /// Of the font in its file.
    pub index: u32,
}

impl SystemFont {
    /// The one Android would show this text in.
    pub fn find(family: &CStr, weight: u16, text: &str) -> Self {
        // Before Android 10 there was no way to ask.
        Self::ask(family, weight, text).unwrap_or(Self {
            path: "/system/fonts/Roboto-Regular.ttf".into(),
            index: 0,
        })
    }

    /// Its name.
    pub fn family(&self) -> String {
        let name = || {
            let data = fs::read(&self.path).ok()?;
            let font = FontRef::from_index(&data, self.index).ok()?;
            let names = font.localized_strings(StringId::FAMILY_NAME);
            Some(names.english_or_first()?.to_string())
        };
        name().unwrap_or_else(|| "Roboto".into())
    }

    fn ask(family: &CStr, weight: u16, text: &str) -> Option<Self> {
        const LIBRARY: &CStr = c"libandroid.so";
        let text: Vec<u16> = match text {
            "" => vec![b'a'.into()],
            text => text.encode_utf16().collect(),
        };
        unsafe {
            let create: extern "C" fn() -> *mut AFontMatcher =
                symbol(LIBRARY, c"AFontMatcher_create")?;
            let destroy: extern "C" fn(*mut AFontMatcher) =
                symbol(LIBRARY, c"AFontMatcher_destroy")?;
            let style: extern "C" fn(*mut AFontMatcher, u16, bool) =
                symbol(LIBRARY, c"AFontMatcher_setStyle")?;
            let find: extern "C" fn(
                *const AFontMatcher,
                *const c_char,
                *const u16,
                u32,
                *mut u32,
            ) -> *mut AFont = symbol(LIBRARY, c"AFontMatcher_match")?;
            let path: extern "C" fn(*const AFont) -> *const c_char =
                symbol(LIBRARY, c"AFont_getFontFilePath")?;
            let index: extern "C" fn(*const AFont) -> usize =
                symbol(LIBRARY, c"AFont_getCollectionIndex")?;
            let close: extern "C" fn(*mut AFont) = symbol(LIBRARY, c"AFont_close")?;

            let matcher = create();
            style(matcher, weight, false);
            let length = text.len() as u32;
            let font = find(matcher, family.as_ptr(), text.as_ptr(), length, null_mut());
            let found = Self {
                path: CStr::from_ptr(path(font)).to_str().ok()?.into(),
                index: index(font) as u32,
            };
            close(font);
            destroy(matcher);
            Some(found)
        }
    }
}

/// A function that this version of Android may not have.
pub unsafe fn symbol<F: Copy>(library: &CStr, name: &CStr) -> Option<F> {
    let library = libc::dlopen(library.as_ptr(), libc::RTLD_NOW);
    let found = libc::dlsym(library, name.as_ptr());
    (!found.is_null()).then(|| std::mem::transmute_copy(&found))
}
