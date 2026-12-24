//! What Android knows about the device: its battery, network, volume and time.

use std::{
    sync::{
        mpsc::{self, Receiver, Sender},
        Mutex, MutexGuard, OnceLock, PoisonError,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use android_activity::AndroidApp;
use egui::Context;
use jni::{
    errors::Result,
    objects::{JObject, JValue},
    JNIEnv,
};

use crate::android::utils::ndk::{string, with_activity};

/// `AudioManager.STREAM_MUSIC`, which also plays the sound of Linux.
const MEDIA: JValue = JValue::Int(3);
/// Between two looks at the system, however often the desktop is drawn.
const PAUSE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, PartialEq)]
pub enum Network {
    Offline,
    Wifi,
    Mobile,
    Cable,
}

#[derive(Clone, PartialEq)]
pub struct State {
    /// The way the user's Android writes it, and whether that has "AM" and "PM".
    pub date: String,
    pub is_24_hour: bool,
    /// In percent, if there is one.
    pub battery: Option<i32>,
    pub charging: bool,
    pub network: Network,
    pub volume: i32,
    pub max_volume: i32,
}

enum Ask {
    Refresh,
    Volume(i32),
    Mute,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static ASKS: OnceLock<Sender<Ask>> = OnceLock::new();

pub fn start(android_app: AndroidApp, ctx: Context) {
    let (asks, asked) = mpsc::channel();
    if ASKS.set(asks).is_ok() {
        thread::spawn(move || watch(&android_app, &ctx, &asked));
    }
}

fn lock() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// As it was at the last `refresh`. Nothing before the first.
pub fn state() -> Option<State> {
    lock().clone()
}

/// Find out what changed. The desktop is drawn again if something did.
pub fn refresh() {
    ask(Ask::Refresh);
}

pub fn set_volume(volume: i32) {
    if let Some(state) = lock().as_mut() {
        state.volume = volume;
    }
    ask(Ask::Volume(volume));
}

/// Turn the sound off, or back on.
pub fn mute() {
    ask(Ask::Mute);
}

fn ask(ask: Ask) {
    if let Some(asks) = ASKS.get() {
        let _ = asks.send(ask);
    }
}

fn watch(android_app: &AndroidApp, ctx: &Context, asked: &Receiver<Ask>) {
    let mut next = Some(Ask::Refresh);
    while let Some(ask) = next.take().or_else(|| asked.recv().ok()) {
        with_activity(android_app, |env, activity| answer(env, activity, &ask));
        next = asked.try_recv().ok();
        if next.is_some() {
            continue;
        }
        let state = with_activity(android_app, read);
        // What was asked for in the meantime is newer.
        next = asked.try_recv().ok();
        if let (Some(_), None) = (&state, &next) {
            let mut last = lock();
            if *last != state {
                *last = state;
                drop(last);
                ctx.request_repaint();
            }
        }
        thread::sleep(PAUSE);
    }
}

fn answer(env: &mut JNIEnv, activity: &JObject, ask: &Ask) -> Result<()> {
    let (method, value) = match *ask {
        Ask::Refresh => return Ok(()),
        Ask::Volume(volume) => ("setStreamVolume", volume),
        // `AudioManager.ADJUST_TOGGLE_MUTE`
        Ask::Mute => ("adjustStreamVolume", 101),
    };
    let audio = service(env, activity, "audio")?;
    let args = [MEDIA, JValue::Int(value), JValue::Int(0)];
    env.call_method(&audio, method, "(III)V", &args).map(drop)
}

fn read(env: &mut JNIEnv, activity: &JObject) -> Result<State> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = JValue::Long(now.unwrap_or_default().as_millis() as i64);
    let class = "android/text/format/DateUtils";
    let signature = "(Landroid/content/Context;JI)Ljava/lang/String;";
    // `DateUtils.FORMAT_SHOW_WEEKDAY`, `SHOW_DATE` and `NO_YEAR`.
    let args = [activity.into(), now, JValue::Int(2 | 16 | 8)];
    let date = env.call_static_method(class, "formatDateTime", signature, &args)?;
    let date = string(env, date.l()?)?;
    let class = "android/text/format/DateFormat";
    let signature = "(Landroid/content/Context;)Z";
    let is_24_hour =
        env.call_static_method(class, "is24HourFormat", signature, &[activity.into()])?;

    let name = env.new_string("android.intent.action.BATTERY_CHANGED")?;
    let filter = "android/content/IntentFilter";
    let filter = env.new_object(filter, "(Ljava/lang/String;)V", &[(&name).into()])?;
    // Without a receiver this returns the last one.
    let signature =
        "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;)Landroid/content/Intent;";
    let receiver = JObject::null();
    let args = [(&receiver).into(), (&filter).into()];
    let battery = env.call_method(activity, "registerReceiver", signature, &args)?;
    let battery = battery.l()?;
    let mut extra = |name: &str| {
        if battery.is_null() {
            return Ok(0);
        }
        let name = env.new_string(name)?;
        let args = [(&name).into(), JValue::Int(0)];
        let value = env.call_method(&battery, "getIntExtra", "(Ljava/lang/String;I)I", &args);
        value?.i()
    };
    let (level, scale, plugged) = (extra("level")?, extra("scale")?, extra("plugged")?);

    let audio = service(env, activity, "audio")?;
    let mut volume = |method| env.call_method(&audio, method, "(I)I", &[MEDIA])?.i();
    Ok(State {
        date,
        is_24_hour: is_24_hour.z()?,
        battery: (level * 100).checked_div(scale),
        charging: plugged != 0,
        volume: volume("getStreamVolume")?,
        max_volume: volume("getStreamMaxVolume")?.max(1),
        network: network(env, activity)?,
    })
}

fn network(env: &mut JNIEnv, activity: &JObject) -> Result<Network> {
    let connectivity = service(env, activity, "connectivity")?;
    let signature = "()Landroid/net/Network;";
    let network = env.call_method(&connectivity, "getActiveNetwork", signature, &[])?;
    let network = network.l()?;
    let signature = "(Landroid/net/Network;)Landroid/net/NetworkCapabilities;";
    let args = [(&network).into()];
    let network = env.call_method(&connectivity, "getNetworkCapabilities", signature, &args)?;
    let network = network.l()?;
    if network.is_null() {
        return Ok(Network::Offline);
    }
    // `NetworkCapabilities.TRANSPORT_WIFI` and `TRANSPORT_CELLULAR`.
    for (transport, kind) in [(1, Network::Wifi), (0, Network::Mobile)] {
        let args = [JValue::Int(transport)];
        if env
            .call_method(&network, "hasTransport", "(I)Z", &args)?
            .z()?
        {
            return Ok(kind);
        }
    }
    Ok(Network::Cable)
}

fn service<'a>(env: &mut JNIEnv<'a>, activity: &JObject, name: &str) -> Result<JObject<'a>> {
    let name = env.new_string(name)?;
    let signature = "(Ljava/lang/String;)Ljava/lang/Object;";
    let service = env.call_method(activity, "getSystemService", signature, &[(&name).into()])?;
    service.l()
}

/// The model of the device, and the version of Android on it.
pub fn device(android_app: &AndroidApp) -> Option<(String, String)> {
    with_activity(android_app, |env, _| {
        let mut read = |class, field| {
            let text = env.get_static_field(class, field, "Ljava/lang/String;")?;
            string(env, text.l()?)
        };
        Ok((
            read("android/os/Build", "MODEL")?,
            read("android/os/Build$VERSION", "RELEASE")?,
        ))
    })
}

/// How many bytes our data takes, which is mostly Linux, and how many are free.
pub fn storage(android_app: &AndroidApp) -> Option<(i64, i64)> {
    with_activity(android_app, |env, activity| {
        let stats = service(env, activity, "storagestats")?;
        let storage = "android/os/storage/StorageManager";
        let storage = env.get_static_field(storage, "UUID_DEFAULT", "Ljava/util/UUID;")?;
        let storage = storage.l()?;
        let args = [(&storage).into()];
        let free = env.call_method(&stats, "getFreeBytes", "(Ljava/util/UUID;)J", &args)?;
        let signature = "()Landroid/content/pm/ApplicationInfo;";
        let info = env.call_method(activity, "getApplicationInfo", signature, &[])?;
        let uid = env.get_field(info.l()?, "uid", "I")?.i()?;
        let args = [(&storage).into(), JValue::Int(uid)];
        let signature = "(Ljava/util/UUID;I)Landroid/app/usage/StorageStats;";
        let used = env.call_method(&stats, "queryStatsForUid", signature, &args)?;
        let used = env.call_method(used.l()?, "getDataBytes", "()J", &[])?;
        Ok((used.j()?, free.j()?))
    })
}

/// The settings page of the app in Android.
pub fn open_android_settings(android_app: &AndroidApp) {
    with_activity(android_app, |env, activity| {
        let name = env.new_string("android.intent.action.APPLICATION_PREFERENCES")?;
        let intent = "android/content/Intent";
        let intent = env.new_object(intent, "(Ljava/lang/String;)V", &[(&name).into()])?;
        let package = "()Ljava/lang/String;";
        let package = env.call_method(activity, "getPackageName", package, &[])?;
        let package = package.l()?;
        let signature = "(Ljava/lang/String;)Landroid/content/Intent;";
        env.call_method(&intent, "setPackage", signature, &[(&package).into()])?;
        start_activity(env, activity, &intent)
    });
}

fn start_activity(env: &mut JNIEnv, activity: &JObject, intent: &JObject) -> Result<()> {
    let signature = "(Landroid/content/Intent;)V";
    let args = [intent.into()];
    env.call_method(activity, "startActivity", signature, &args)
        .map(drop)
}

/// End everything, also in Linux, and start again.
pub fn restart(android_app: &AndroidApp) {
    with_activity(android_app, |env, activity| {
        let name = "()Landroid/content/ComponentName;";
        let name = env.call_method(activity, "getComponentName", name, &[])?;
        let name = name.l()?;
        let intent = "android/content/Intent";
        let signature = "(Landroid/content/ComponentName;)Landroid/content/Intent;";
        let args = [(&name).into()];
        let intent = env.call_static_method(intent, "makeRestartActivityTask", signature, &args)?;
        start_activity(env, activity, &intent.l()?)?;
        // Android starts a new process for it once this one is gone, and ends what Linux ran in it.
        let us = JValue::Int(std::process::id() as i32);
        env.call_static_method("android/os/Process", "killProcess", "(I)V", &[us])
            .map(drop)
    });
}

/// End everything, also in Linux: see `MainEvent::Destroy` in the main loop.
pub fn quit(android_app: &AndroidApp) {
    with_activity(android_app, |env, activity| {
        env.call_method(activity, "finishAndRemoveTask", "()V", &[])
            .map(drop)
    });
}
