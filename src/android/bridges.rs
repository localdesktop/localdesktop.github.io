//! What Android has for Linux: some of it once the user agrees, see `Bridge`, and some on pages of
//! Android itself, see `Door`.

use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use android_activity::AndroidApp;
use jni::{
    objects::{JClass, JString},
    JNIEnv,
};

use super::{
    app::event_loop::{send_event, AppUserEvent},
    desktop::shell::Action,
    external_display,
    proot::{account, setup::write_file},
    utils::ndk::{ask_java, call_java},
};
use crate::core::config::arch_fs_root;

/// Where Linux programs look for cards and sticks, in a folder for each user.
pub const MEDIA: &str = "/run/media";
/// How long the user may take to agree, and still gets what he clicked on.
const PATIENCE: Duration = Duration::from_secs(300);

/// Something of Android that Linux can use once the user agrees. `Bridges.java` knows them by the
/// same names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bridge {
    Files,
    Notify,
    Keyboard,
    Microphone,
    Camera,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    /// This Android can't do it, or does it without being asked. Not to be shown.
    Unavailable,
    Off,
    /// Android asks the user right now.
    Waiting,
    On,
}

pub struct About {
    pub name: &'static str,
    /// What it is good for.
    pub text: &'static str,
    pub symbol: &'static str,
    /// More words to find it by, in lower case.
    pub words: &'static str,
}

impl Bridge {
    pub const ALL: [Self; 5] = [
        Self::Files,
        Self::Notify,
        Self::Keyboard,
        Self::Microphone,
        Self::Camera,
    ];

    pub fn about(self) -> &'static About {
        match self {
            Self::Files => &About {
                name: "Android files",
                text: "Photos, downloads, SD cards and USB sticks",
                symbol: "phone",
                words: "phone storage pictures camera documents memory card drive",
            },
            Self::Notify => &About {
                name: "Notifications on the phone",
                text: "From Linux apps, while the desktop is hidden",
                symbol: "bell",
                words: "messages alerts",
            },
            Self::Keyboard => &About {
                name: "Alt+Tab and Super key",
                text: "For the desktop instead of Android",
                symbol: "keyboard",
                words: "shortcuts windows key accessibility",
            },
            Self::Microphone => &About {
                name: "Microphone",
                text: "For calls and recordings in Linux apps",
                symbol: "microphone",
                words: "sound audio voice speak",
            },
            Self::Camera => &About {
                name: "Camera",
                text: "For video calls in Linux apps",
                symbol: "video",
                words: "webcam film",
            },
        }
    }

    pub fn state(self) -> State {
        lock().states[self as usize]
    }

    pub fn is_on(self) -> bool {
        self.state() == State::On
    }
}

/// A page of Android's settings.
pub struct Door {
    pub name: &'static str,
    pub symbol: &'static str,
    /// More words to find it by, in lower case.
    pub words: &'static str,
    /// The first one that this Android has opens.
    pages: &'static str,
}

pub const INTERNET: Door = Door {
    name: "Internet",
    symbol: "wifi",
    words: "wi-fi wifi wlan wireless network mobile data airplane mode",
    pages: "android.settings.panel.action.INTERNET_CONNECTIVITY android.settings.WIFI_SETTINGS",
};
pub const SOUND: Door = Door {
    name: "Sound output",
    symbol: "volume",
    words: "audio speaker headphones earbuds volume",
    pages: "output android.settings.panel.action.VOLUME android.settings.SOUND_SETTINGS",
};
pub const BATTERY: Door = Door {
    name: "Battery",
    symbol: "battery",
    words: "power saving saver charge",
    pages: "android.intent.action.POWER_USAGE_SUMMARY",
};
pub const STORAGE: Door = Door {
    name: "Storage",
    symbol: "disk",
    words: "sd card usb stick drive eject format space",
    pages: "android.settings.INTERNAL_STORAGE_SETTINGS",
};
pub const APP: Door = Door {
    name: "Local Desktop in Android",
    symbol: "settings",
    words: "other desktops wireless display port restart",
    pages: "android.intent.action.APPLICATION_PREFERENCES",
};
pub const POINTER: Door = Door {
    name: "Pointer speed",
    symbol: "mouse",
    words: "mouse touchpad cursor",
    // It has no page of its own that apps can open.
    pages: "android.settings.SETTINGS",
};
pub const DOORS: &[Door] = &[
    INTERNET,
    Door {
        name: "Bluetooth",
        symbol: "bluetooth",
        words: "mouse keyboard headphones controller pair devices",
        pages: "android.settings.BLUETOOTH_SETTINGS",
    },
    SOUND,
    BATTERY,
    STORAGE,
    Door {
        name: "VPN",
        symbol: "lock",
        words: "network tunnel wireguard privacy",
        pages: "android.settings.VPN_SETTINGS",
    },
    Door {
        name: "Hotspot",
        symbol: "mobile",
        words: "tethering share internet",
        pages: "android.settings.TETHER_SETTINGS android.settings.WIRELESS_SETTINGS",
    },
    Door {
        name: "Cast",
        symbol: "display",
        words: "screen mirroring tv chromecast wireless display miracast",
        pages: "android.settings.CAST_SETTINGS",
    },
    Door {
        name: "Printers",
        symbol: "printer",
        words: "printing print scan",
        pages: "android.settings.ACTION_PRINT_SETTINGS",
    },
    Door {
        name: "Date and time",
        symbol: "clock",
        words: "time zone clock 24-hour",
        pages: "android.settings.DATE_SETTINGS",
    },
    Door {
        name: "Language",
        symbol: "text",
        words: "region locale",
        pages: "android.settings.LOCALE_SETTINGS",
    },
    Door {
        name: "Home app",
        symbol: "home",
        words: "launcher default start screen",
        pages: "android.settings.HOME_SETTINGS",
    },
    Door {
        name: "Developer options",
        symbol: "code",
        words: "child process restrictions phantom debugging adb",
        pages: "android.settings.APPLICATION_DEVELOPMENT_SETTINGS",
    },
    APP,
];

pub fn open(android_app: &AndroidApp, door: &Door) {
    call_java(android_app, "Bridges", "open", |env| {
        Ok(vec![env.new_string(door.pages)?.into()])
    });
}

/// An SD card or a USB stick.
#[derive(Clone)]
pub struct Volume {
    /// In Linux.
    pub path: PathBuf,
    /// Android only lets apps to a stick that started with the right to it.
    pub needs_restart: bool,
}

struct Phone {
    states: [State; Bridge::ALL.len()],
    volumes: Vec<Volume>,
    /// Those the user wasn't told of yet.
    new_volumes: Vec<Volume>,
    layout: Option<String>,
    /// What to do once this one is on, and since when.
    wish: Option<(Bridge, Action, Instant)>,
}

/// As it was at the last `refresh`.
static PHONE: Mutex<Phone> = Mutex::new(Phone {
    states: [State::Unavailable; Bridge::ALL.len()],
    volumes: Vec::new(),
    new_volumes: Vec::new(),
    layout: None,
    wish: None,
});

fn lock() -> MutexGuard<'static, Phone> {
    PHONE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn volumes() -> Vec<Volume> {
    lock().volumes.clone()
}

/// Those that were plugged in since the last call.
pub fn new_volumes() -> Vec<Volume> {
    std::mem::take(&mut lock().new_volumes)
}

/// That of the keyboard that is connected, if it tells, as `Settings::layout` calls it.
pub fn keyboard_layout() -> Option<String> {
    lock().layout.clone()
}

/// Known by what is next to L, next to P, and on the 3 with Shift.
fn layout_by(letters: &str) -> Option<String> {
    let letters: Vec<_> = letters.chars().collect();
    let layout = match letters[..] {
        ['ö', 'ü', _] => "de",
        ['ö', _, _] => "se",
        ['ø', _, _] => "no",
        ['æ', 'å', _] => "dk",
        ['æ', _, _] => "is",
        ['m', _, _] => "fr",
        ['ñ', '´', _] => "latam",
        ['ñ', _, _] => "es",
        ['ò', _, _] => "it",
        ['ç', '+', _] => "pt",
        ['ç', _, _] => "br",
        ['ş', _, _] => "tr",
        ['é', _, _] => "hu",
        ['ů', _, _] => "cz",
        ['ô', _, _] => "sk",
        ['č', _, _] => "hr",
        [';', _, '£'] => "gb",
        _ => return None,
    };
    Some(layout.into())
}

/// Let Android ask the user, and do `then` once he agreed. If it is on already that happens right
/// away, and without `then` Android shows where to turn it off.
pub fn connect(android_app: &AndroidApp, bridge: Bridge, then: Option<Action>) {
    let mut phone = lock();
    let is_on = phone.states[bridge as usize] == State::On;
    if !is_on {
        phone.states[bridge as usize] = State::Waiting;
    }
    phone.wish = then.map(|it| (bridge, it, Instant::now()));
    if is_on && phone.wish.is_some() {
        return send_event(AppUserEvent::Bridges);
    }
    drop(phone);
    call_java(android_app, "Bridges", "ask", |env| {
        Ok(vec![env.new_string(format!("{bridge:?}"))?.into()])
    });
}

/// What `connect` was to do, if it is time for that.
pub fn wished() -> Option<Action> {
    let mut phone = lock();
    let (bridge, _, since) = phone.wish.as_ref()?;
    let is_on = phone.states[*bridge as usize] == State::On;
    if !is_on && since.elapsed() < PATIENCE {
        return None;
    }
    phone.wish.take().filter(|_| is_on).map(|(_, then, _)| then)
}

/// What to tell while Android asks the user.
pub fn waiting() -> &'static str {
    match external_display::with_surfaces(|it| !it.is_empty()) {
        true => "Continue on the phone",
        false => "Waiting for Android",
    }
}

/// Read everything again, on a thread. `returned`: the user is back, with or without an answer.
pub fn refresh(android_app: &AndroidApp, returned: bool) {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let android_app = android_app.clone();
    thread::spawn(move || {
        let _guard = ONE_AT_A_TIME.lock();
        let names = Bridge::ALL.map(|it| format!("{it:?}")).join(" ");
        let read = ask_java(&android_app, "Bridges", "read", |env| {
            Ok(vec![env.new_string(names)?.into()])
        });
        let Some(read) = read else {
            return;
        };
        let mut read = read.split('\0');
        let mut states = Bridge::ALL.map(|_| match read.next() {
            Some("1") => State::On,
            Some("0") => State::Off,
            _ => State::Unavailable,
        });
        let layout = read.next().and_then(layout_by);
        let volumes: Vec<_> = read.collect();
        let volumes = mount(&volumes, states[Bridge::Files as usize] == State::On);
        let mut phone = lock();
        for (state, before) in states.iter_mut().zip(phone.states) {
            if !returned && *state == State::Off && before == State::Waiting {
                *state = before;
            }
        }
        // Those that are there from the start are nothing new.
        if phone.states[Bridge::Files as usize] != State::Unavailable {
            let known = std::mem::take(&mut phone.volumes);
            let new = volumes.iter();
            let new = new.filter(|new| !known.iter().any(|it| it.path == new.path));
            phone.new_volumes.extend(new.cloned());
        }
        (phone.states, phone.volumes, phone.layout) = (states, volumes, layout);
        drop(phone);
        send_event(AppUserEvent::Bridges);
    });
}

/// Put cards and sticks where Linux programs look for them. `volumes` are their folders on Android,
/// each followed by the name.
fn mount(volumes: &[&str], may_read: bool) -> Vec<Volume> {
    let Some(user) = account::current() else {
        return Vec::new();
    };
    let folder = Path::new(MEDIA).join(user.name);
    let host = PathBuf::from(format!("{}{}", arch_fs_root(), folder.display()));
    let _ = fs::create_dir_all(&host);
    let mut links: Vec<(String, &str)> = Vec::new();
    for volume in volumes.chunks_exact(2) {
        let mut name = volume[1].replace('/', "-");
        while links.iter().any(|it| it.0 == name) {
            name += " 2";
        }
        links.push((name, volume[0]));
    }
    // Programs may be using the others right now, or have saved something of their own here.
    for old in fs::read_dir(&host).into_iter().flatten().flatten() {
        let stays = |to: &Path| {
            links
                .iter()
                .any(|it| old.file_name() == *it.0 && to == Path::new(it.1))
        };
        if fs::read_link(old.path()).is_ok_and(|to| !stays(&to)) {
            let _ = fs::remove_file(old.path());
        }
    }
    let mount = |(name, at): (String, &str)| {
        let _ = symlink(at, host.join(&name));
        Volume {
            path: folder.join(name),
            needs_restart: may_read && fs::read_dir(at).is_err(),
        }
    };
    links.into_iter().map(mount).collect()
}

/// Something that `refresh` finds changed.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_Bridges_nativeOnChanged(_: JNIEnv, _: JClass) {
    send_event(AppUserEvent::AndroidChanged);
}

/// Look up names where Android does, such as in a VPN: `servers` is for `resolv.conf`.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_Bridges_nativeOnNetwork(
    mut env: JNIEnv,
    _: JClass,
    servers: JString,
) {
    const PATH: &str = "etc/resolv.conf";
    const OURS: &str = "# Written by Local Desktop\n";
    let old = fs::read_to_string(Path::new(arch_fs_root()).join(PATH)).unwrap_or(OURS.into());
    // The second one is that of Arch Linux ARM, and any other the user's.
    let is_ours = old.starts_with(OURS) || old == "nameserver 1.1.1.1\n";
    if let (true, Ok(servers)) = (is_ours, env.get_string(&servers)) {
        write_file(PATH, format!("{OURS}{}", String::from(servers)), 0o644);
    }
}
