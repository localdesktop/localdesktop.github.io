//! What the user chose on the desktop's settings page.

use std::{
    collections::BTreeMap,
    fs, io,
    mem::MaybeUninit,
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::{Path, PathBuf},
    sync::mpsc::{channel, Sender},
    thread,
};

use egui::Color32;
use rustix::{
    fs::inotify::{self, CreateFlags, WatchFlags},
    io::Errno,
};
use serde::{de::DeserializeOwned, Deserialize, Deserializer, Serialize};

use super::{
    apps::files::{Sort, View},
    search::extension::Changes,
    session,
    shell::{
        frame::CONTROLS,
        icons,
        theme::{self, Palette},
    },
};
use crate::{
    android::{
        proot::{account, setup::write_file},
        utils::ndk::SystemFont,
    },
    core::config::arch_fs_root,
};

const NAME: &str = "localdesktop";

/// Which edge of the screen shows the dock.
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DockPosition {
    #[default]
    Bottom,
    Left,
    Right,
}

impl DockPosition {
    pub fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Like Android unless it is set.
    dark: Option<bool>,
    #[serde(skip)]
    pub android_is_dark: bool,
    /// One of `theme::ACCENTS`, or `ANDROID`.
    pub accent: String,
    #[serde(skip)]
    pub android_accent: Option<Color32>,
    /// How much larger everything is than what fits the phone's screen, in pixels per point.
    pub extra_scale: f32,
    /// The other screens there were, from left to right, and the same for them.
    pub displays: Vec<(String, f32)>,
    /// Of the keyboard: see `Keyboard::new`. `ANDROID` is that of the one Android has.
    #[serde(alias = "layout", deserialize_with = "layouts")]
    pub layouts: Vec<String>,
    /// Which of them is on.
    #[serde(skip)]
    pub layout: usize,
    #[serde(skip)]
    pub android_layout: Option<String>,
    /// Milliseconds until a key repeats, and how often it does in a second.
    pub repeat: (i32, i32),
    /// Up to `FASTEST`, twice as fast every 2.5 steps. Android has its own for the phone's screen.
    pub pointer_speed: i32,
    /// What is on the screen follows the wheel, or the fingers.
    pub natural_mouse: bool,
    pub natural_touchpad: bool,
    /// Fingers on the phone's own screen move the pointer.
    pub trackpad: bool,
    /// The keys the user gave to what is in `SHORTCUTS`.
    pub shortcuts: BTreeMap<String, String>,
    pub own_shortcuts: Vec<OwnShortcut>,
    /// Linux apps are in English, whatever Android's language is.
    pub english_apps: bool,
    /// Those of Android are in Applications and in search too.
    pub android_apps: bool,
    /// The names of the apps that are always in the dock.
    pub pinned: Vec<String>,
    /// Which edge of the screen shows the dock.
    pub dock_position: DockPosition,
    /// Also move the dock to `dock_position` on the phone's screen in portrait mode.
    pub dock_in_portrait: bool,
    /// The dock leaves its place to windows.
    pub hide_dock: bool,
    /// Windows have their buttons where the Mac has them, and not where Windows does.
    pub mac_buttons: bool,
    pub files: View,
    /// The folder whose files are on the desktop, by its path from the user's home.
    pub desktop: Option<String>,
    pub desktop_sort: Sort,
    /// Linux could show notifications on the phone, and the user knows.
    pub knows_notify: bool,
    /// Those of search, by their ids.
    pub extensions: BTreeMap<String, Changes>,
}

/// The accent of the phone, or the layout of its keyboard.
pub const ANDROID: &str = "android";
pub const FASTEST: i32 = 10;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct OwnShortcut {
    /// Of the app, or a command.
    pub name: String,
    /// The id of its entry.
    pub app: Option<String>,
    pub keys: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dark: None,
            android_is_dark: false,
            accent: theme::ACCENTS[0].0.into(),
            android_accent: None,
            extra_scale: 0.0,
            displays: Vec::new(),
            layouts: vec![ANDROID.into()],
            layout: 0,
            android_layout: None,
            repeat: (400, 30),
            pointer_speed: FASTEST / 2,
            natural_mouse: false,
            natural_touchpad: true,
            trackpad: false,
            shortcuts: BTreeMap::new(),
            own_shortcuts: Vec::new(),
            english_apps: false,
            android_apps: false,
            pinned: ["files", "firefox", "terminal", "settings"]
                .map(Into::into)
                .into(),
            dock_position: DockPosition::default(),
            dock_in_portrait: false,
            hide_dock: false,
            mac_buttons: false,
            files: View::default(),
            desktop: None,
            desktop_sort: Sort::default(),
            knows_notify: false,
            extensions: BTreeMap::new(),
        }
    }
}

/// In the user's home, so it moves along with it.
fn path(name: &str) -> Option<PathBuf> {
    let home = account::current()?.home;
    Some(PathBuf::from(format!(
        "{}{home}/.config/{name}.json",
        arch_fs_root()
    )))
}

fn read<T: DeserializeOwned>(name: &str) -> Option<T> {
    let text = path(name).and_then(|path| fs::read(path).ok());
    text.and_then(|text| serde_json::from_slice(&text).ok())
}

pub fn load<T: DeserializeOwned + Default>(name: &str) -> T {
    read(name).unwrap_or_default()
}

pub fn save(name: &str, what: &impl Serialize) {
    let Some(path) = path(name) else { return };
    let write = || {
        replace(&path, serde_json::to_vec_pretty(what)?)?;
        // Extensions of search may need passwords.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
    };
    if let Err(error) = write() {
        log::warn!("Failed to save {name}: {error}");
    }
}

/// Saves the newest of what it gets, on a thread.
pub fn saver<T: Serialize + Send + 'static>(name: &'static str) -> Sender<T> {
    let (sender, changed) = channel();
    thread::spawn(move || {
        while let Ok(it) = changed.recv() {
            save(name, &changed.try_iter().last().unwrap_or(it));
        }
    });
    sender
}

/// Up to version 4.1.1 there was one, and "us" unless the user chose another.
fn layouts<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Layouts {
        One(String),
        All(Vec<String>),
    }
    Ok(match Layouts::deserialize(from)? {
        Layouts::One(it) if it == "us" => vec![ANDROID.into()],
        Layouts::One(it) => vec![it],
        Layouts::All(all) => all,
    })
}

/// Write a file. On a full disk the old one stays.
pub fn replace(path: &Path, content: impl AsRef<[u8]>) -> io::Result<()> {
    fs::create_dir_all(path.with_file_name(""))?;
    let new = path.with_extension("new");
    fs::write(&new, content)?;
    fs::rename(new, path)
}

/// The buttons of windows that apps draw on their own, with symbols from the icon theme: the names
/// there and here, and the shapes in a square of 16 units. They have no lines, which GTK can't tint.
const WINDOW_BUTTONS: [(&str, &str, &str); 4] = [
    (
        "close",
        "close",
        "M4 5l3 3-3 3 1 1 3-3 3 3 1-1-3-3 3-3-1-1-3 3-3-3z",
    ),
    ("minimize", "minus", "M4 7.3h8v1.4H4z"),
    (
        "maximize",
        "maximize",
        "M3.2 3.2h9.6v9.6H3.2zM4.6 4.6v6.8h6.8V4.6z",
    ),
    (
        "restore",
        "restore",
        "M2.6 5.6h7.8v7.8H2.6zM4 7v5h5V7zM5.6 5.6v-3h7.8v7.8h-3V9H12V4H7v1.6z",
    ),
];

/// GTK 3 has no accents, only themes. The apps of GTK 4 know the name of ours, but not its shade.
fn write_gtk_themes(accent: Color32, gtk3: &str, variant: &str, mac: bool) -> io::Result<()> {
    let Some(settings) = path(NAME) else {
        return Ok(());
    };
    let config = settings.with_file_name("");
    let hex = |color: Color32| color.to_hex()[..7].to_string();
    let (text, edge) = (
        hex(theme::text_on(accent)),
        hex(accent.lerp_to_gamma(Color32::BLACK, 0.2)),
    );
    let accent = hex(accent);
    let theme = config.join(format!("../.local/share/themes/{gtk3}/gtk-3.0"));
    fs::create_dir_all(&theme)?;
    fs::write(
        theme.join("gtk.css"),
        include_str!("../../../assets/ui/gtk3.css")
            .replace("VARIANT", variant)
            .replace("ACCENT", &accent)
            .replace("TEXT", &text)
            .replace("EDGE", &edge),
    )?;
    let folder = config.join("../.local/share/icons/Adwaita/symbolic/ui");
    fs::create_dir_all(&folder)?;
    let root = format!("--accent-bg-color: {accent}; --accent-fg-color: {text};");
    let mut style = format!(":root {{ {root} }}\n");
    for (index, (name, symbol, shape)) in WINDOW_BUTTONS.into_iter().enumerate() {
        let mut picture = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'>\
             <path d='{shape}'/></svg>"
        );
        if mac {
            let colors = CONTROLS[index.min(2)];
            picture = icons::mac_button(symbol, colors);
            // GTK 4 only shows its shape.
            let button = format!("windowcontrols button.{name}:not(:backdrop)");
            style += &format!("{button} {{ color: {}; }}\n", hex(colors.0));
        }
        fs::write(folder.join(format!("window-{name}-symbolic.svg")), picture)?;
    }
    let gtk4 = config.join("gtk-4.0/gtk.css");
    const OURS: &str = "/* Written by Local Desktop. Remove this line to keep your changes. */";
    let old = fs::read_to_string(&gtk4);
    if old.is_ok_and(|it| !it.starts_with(OURS)) {
        return Ok(());
    }
    fs::create_dir_all(gtk4.with_file_name(""))?;
    fs::write(gtk4, format!("{OURS}\n{style}"))
}

/// The apps of KDE only read this when they start.
fn write_kde_theme(palette: Palette) {
    let rgb = |color: Color32| format!("{},{},{}", color.r(), color.g(), color.b());
    let (paper, soft) = (rgb(palette.paper), rgb(palette.soft));
    let (text, muted, link) = (rgb(palette.text), rgb(palette.muted), rgb(palette.link));
    let (accent, on_accent) = (rgb(palette.chosen), rgb(palette.on_chosen));
    let mut scheme = "[General]\nName=Local Desktop\n".to_string();
    let around = [&soft, &paper, &text, &muted, &link];
    let chosen = [&accent, &accent, &on_accent, &on_accent, &on_accent];
    for (part, [ground, other, text, muted, link]) in [
        ("Window", around),
        ("Button", around),
        ("Header", around),
        ("Tooltip", around),
        ("View", [&paper, &soft, &text, &muted, &link]),
        ("Selection", chosen),
    ] {
        scheme += &format!(
            "[Colors:{part}]
BackgroundNormal={ground}
BackgroundAlternate={other}
ForegroundNormal={text}
ForegroundInactive={muted}
ForegroundActive={link}
ForegroundLink={link}
DecorationFocus={accent}
DecorationHover={accent}
"
        );
    }
    let path = "usr/local/share/color-schemes/LocalDesktop.colors";
    write_file(path, &scheme, 0o644);
    // Not all of them know schemes.
    let choice = format!("[UiSettings]\nColorScheme=LocalDesktop\n{scheme}");
    write_file("etc/xdg/localdesktop/kdeglobals", choice, 0o644);
}

impl Settings {
    pub fn load() -> Self {
        load(NAME)
    }

    pub fn save(&self) {
        save(NAME, self);
    }

    /// Take over what another program wrote, unless that is no JSON.
    pub fn reload(&mut self) {
        if let Some(new) = read::<Self>(NAME) {
            *self = Self {
                android_is_dark: self.android_is_dark,
                android_accent: self.android_accent,
                layout: self.layout,
                android_layout: self.android_layout.take(),
                ..new
            };
        }
    }

    /// Call this whenever the file was written, also by us.
    pub fn watch(changed: impl Fn() + Send + 'static) {
        let watch = move || -> io::Result<()> {
            let path = path(NAME).ok_or(io::ErrorKind::NotFound)?;
            fs::create_dir_all(path.with_file_name(""))?;
            let inotify = inotify::init(CreateFlags::CLOEXEC)?;
            let written = WatchFlags::MOVED_TO | WatchFlags::CLOSE_WRITE;
            inotify::add_watch(&inotify, path.with_file_name(""), written)?;
            let mut buffer = [MaybeUninit::uninit(); 4096];
            let mut events = inotify::Reader::new(&inotify, &mut buffer);
            loop {
                let file = match events.next() {
                    Err(Errno::INTR) => continue,
                    file => file?,
                };
                let file = file.file_name().map(|it| it.to_bytes());
                if file == path.file_name().map(|it| it.as_bytes()) {
                    changed();
                }
            }
        };
        thread::spawn(move || {
            if let Err(error) = watch() {
                log::warn!("Failed to watch the settings: {error}");
            }
        });
    }

    /// For the screen with this name.
    pub fn extra_scale(&mut self, screen: &str) -> &mut f32 {
        match self.displays.iter_mut().find(|it| it.0 == screen) {
            Some((_, extra)) => extra,
            None => &mut self.extra_scale,
        }
    }

    pub fn is_dark(&self) -> bool {
        self.dark.unwrap_or(self.android_is_dark)
    }

    pub fn toggle_dark(&mut self) {
        self.dark = Some(!self.is_dark()).filter(|it| *it != self.android_is_dark);
    }

    pub fn layout(&self) -> &str {
        let chosen = self.layouts.get(self.layout).or(self.layouts.first());
        self.resolve(chosen.map_or(ANDROID, |it| it))
    }

    fn resolve<'a>(&'a self, layout: &'a str) -> &'a str {
        match layout {
            ANDROID => self.android_layout.as_deref().unwrap_or("us"),
            _ => layout,
        }
    }

    pub fn next_layout(&mut self) {
        self.layout = (self.layout + 1) % self.layouts.len().max(1);
    }

    /// Such as "DE", if there is more than one, and with a number if that says the same.
    pub fn layout_sign(&self) -> Option<String> {
        let short = |it: &String| {
            let id = self.resolve(it);
            id.split(':').next().unwrap_or(id).to_uppercase()
        };
        let all: Vec<_> = self.layouts.iter().map(short).collect();
        let sign = all.get(self.layout).filter(|_| all.len() > 1)?;
        let same = |all: &[String]| all.iter().filter(|it| *it == sign).count();
        Some(match same(&all) {
            1 => sign.clone(),
            _ => format!("{sign} {}", same(&all[..=self.layout])),
        })
    }

    /// How many times as far as it would the pointer goes.
    pub fn pointer_speed(&self) -> f32 {
        2f32.powf((self.pointer_speed - FASTEST / 2) as f32 / 2.5)
    }

    /// Its name, or that of the most similar one, since other apps only know a few.
    pub fn accent(&self) -> (&'static str, Color32) {
        let android = self.android_accent.filter(|_| self.accent == ANDROID);
        if let Some(color) = android {
            let far = |other: Color32| -> i32 {
                let parts = color.to_array().into_iter().zip(other.to_array());
                parts.map(|(a, b)| (a as i32 - b as i32).pow(2)).sum()
            };
            let nearest = theme::ACCENTS.iter().min_by_key(|it| far(it.1));
            return (nearest.unwrap_or(&theme::ACCENTS[0]).0, color);
        }
        let chosen = theme::ACCENTS.iter().find(|it| it.0 == self.accent);
        *chosen.unwrap_or(&theme::ACCENTS[0])
    }

    /// Make Linux apps look like ours.
    pub fn apply_theme(&self, palette: Palette) {
        write_kde_theme(palette);
        let (scheme, variant) = match self.is_dark() {
            true => ("prefer-dark", "-dark"),
            false => ("default", ""),
        };
        let accent = self.accent();
        let gtk3 = format!("localdesktop-{}{variant}", accent.0);
        let color = theme::chosen(accent.1);
        if let Err(error) = write_gtk_themes(color, &gtk3, variant, self.mac_buttons) {
            log::warn!("Failed to write the themes of GTK: {error}");
        }
        let font = SystemFont::find(c"sans-serif", 400, "").family();
        let buttons = match self.mac_buttons {
            true => "close,minimize,maximize:",
            false => ":minimize,maximize,close",
        };
        // Without D-Bus the apps that are open wouldn't notice. Xfce leaves its icon theme behind.
        session::run(&format!(
            r#"until [ -S "$XDG_RUNTIME_DIR/bus" ]; do sleep 0.2; done
            set_up() {{ gsettings set org.gnome.desktop.interface "$@"; }}
            set_up color-scheme {scheme}
            set_up gtk-theme {gtk3}
            set_up accent-color {}
            set_up gtk-enable-primary-paste true
            set_up font-name '{font} 10.5'
            [ "$(gsettings get org.gnome.desktop.interface icon-theme)" = "'elementary'" ] &&
                gsettings reset org.gnome.desktop.interface icon-theme
            gsettings set org.gnome.desktop.wm.preferences button-layout {buttons}"#,
            accent.0
        ));
    }
}
