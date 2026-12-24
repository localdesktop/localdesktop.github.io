//! The apps that can be started: ours, and those with a `.desktop` file in Linux.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Instant, SystemTime},
};

use egui::Context;

use super::{
    android_apps,
    apps::OurApp,
    language::Language,
    pictures::{self, host_path},
    session::quote,
    shell::Action,
    windows::Window,
};
use crate::android::proot::account;

/// Tools that come along with libraries. Nobody installed them to use them.
const TOOLS: [&str; 7] = [
    "avahi-discover",
    "bssh",
    "bvnc",
    // Kate brings it, and does the same.
    "org.kde.kwrite",
    "qv4l2",
    "qvidcap",
    "xfce4-appfinder",
];

#[derive(Default)]
pub struct Entry {
    /// The name of its `.desktop` file, which its windows mostly use as their app id.
    pub id: String,
    /// Where we find that file.
    pub file: PathBuf,
    pub name: String,
    /// The name or path of its picture.
    pub icon: String,
    /// More words to find it by.
    pub keywords: Vec<String>,
    pub mime_types: Vec<String>,
    /// What to run, with the placeholders of `Exec` still in it. Ours have none.
    pub command: Option<String>,
    /// The app id of its windows, if it isn't `id`.
    window_class: String,
    /// More things it can start with, such as a private window: their names and commands.
    pub actions: Vec<(String, String)>,
    /// It has no window of its own.
    in_terminal: bool,
    /// Where Ctrl+C doesn't copy.
    pub is_terminal: bool,
    /// Where it wants to run.
    folder: String,
    /// It isn't for menus, but it can open files.
    is_helper: bool,
}

impl Entry {
    fn ours(id: &str, name: &str, keywords: &str, mime_type: &str) -> Self {
        Self {
            id: id.into(),
            file: host_path(&format!("/usr/local/share/applications/{id}.desktop")),
            name: name.into(),
            icon: id.into(),
            keywords: list(keywords),
            mime_types: list(mime_type),
            ..Default::default()
        }
    }

    pub fn android(id: String, name: &str, icon: &str) -> Self {
        Self {
            id,
            name: name.into(),
            icon: icon.into(),
            ..Default::default()
        }
    }

    /// Start it, with a file to open if there is one.
    pub fn start(&self, file: Option<&Path>) -> Action {
        if let Some(activity) = self.id.strip_prefix(android_apps::PREFIX) {
            return Action::StartInAndroid(activity.into());
        }
        match (&self.command, self.id.as_str()) {
            (Some(command), _) => self.run(command, file),
            (None, "files") => Action::Open(OurApp::Files(file.map(Into::into))),
            (None, "settings") => Action::Open(OurApp::Settings),
            (None, _) => Action::Open(match file {
                Some(folder) => OurApp::terminal_in(folder),
                None => OurApp::Terminal(None),
            }),
        }
    }

    /// One more window, for those that would show the one they have.
    pub fn start_window(&self) -> Action {
        match self.actions.iter().find(|(name, _)| is_new_window(name)) {
            Some((_, command)) => self.run(command, None),
            None => self.start(None),
        }
    }

    /// Run `command` or that of one of the `actions`.
    pub fn run(&self, command: &str, file: Option<&Path>) -> Action {
        let mut command = self.fill_in(command, file);
        if !self.folder.is_empty() {
            command = format!("cd {}; {command}", quote(&self.folder));
        }
        if self.in_terminal {
            return Action::Open(OurApp::Terminal(Some(command)));
        }
        Action::Start {
            app: self.id.clone(),
            command,
        }
    }

    /// A shell command, with values for the placeholders.
    fn fill_in(&self, command: &str, file: Option<&Path>) -> String {
        let file = file.unwrap_or(Path::new("")).to_string_lossy();
        let mut words = Vec::new();
        for word in split(command) {
            if word == "%i" {
                if !self.icon.is_empty() {
                    words.extend(["--icon".to_string(), self.icon.clone()]);
                }
                continue;
            }
            let mut filled = String::new();
            let mut chars = word.chars();
            while let Some(next) = chars.next() {
                match (next, if next == '%' { chars.next() } else { None }) {
                    ('%', Some('f' | 'F' | 'u' | 'U')) => filled += &file,
                    ('%', Some('c')) => filled += &self.name,
                    ('%', Some('%')) => filled.push('%'),
                    ('%', _) => {}
                    _ => filled.push(next),
                }
            }
            if !filled.is_empty() || word.is_empty() {
                words.push(filled);
            }
        }
        let is_variable = |it: &String| it == "env" || it.contains('=');
        if let Some(program) = words.iter().position(|it| !is_variable(it)) {
            if has_sandbox(&words[program]) {
                words.insert(program + 1, "--no-sandbox".into());
            }
        }
        let words: Vec<_> = words.iter().map(quote).collect();
        words.join(" ")
    }

    /// How well it fits what someone types, best first. `query` is in lowercase.
    pub fn rank(&self, query: &str) -> Option<usize> {
        let name = self.name.to_lowercase();
        let starts = |text: &str| {
            let mut words = text.split(|it: char| !it.is_alphanumeric());
            words.any(|word| word.starts_with(query))
        };
        let more = |it: &String| starts(&it.to_lowercase()) || it.to_lowercase().starts_with(query);
        [
            name.starts_with(query),
            starts(&name),
            name.contains(query),
            self.keywords.iter().any(more),
        ]
        .iter()
        .position(|fits| *fits)
    }
}

pub fn is_new_window(action: &str) -> bool {
    action.eq_ignore_ascii_case("new window")
}

pub struct Entries {
    all: Vec<Arc<Entry>>,
    helpers: Vec<Arc<Entry>>,
    pub android: Vec<Arc<Entry>>,
    pub language: Language,
    /// Where they are from, and when that changed last.
    sources: Vec<(PathBuf, Option<SystemTime>)>,
    pub loaded: Instant,
}

impl Entries {
    pub fn load(language: Language) -> Self {
        let home = account::current().map(|it| it.home).unwrap_or_default();
        let mut sources = Vec::new();
        // Files in later folders replace those with the same name in earlier ones.
        let mut entries = BTreeMap::new();
        let keys = language.keys();
        for folder in [
            "/usr/share/applications".to_string(),
            "/usr/local/share/applications".to_string(),
            format!("{home}/.local/share/applications"),
        ] {
            read_folder(host_path(&folder), "", &keys, &mut sources, &mut entries);
        }
        for ours in [
            Entry::ours("terminal", "Terminal", "Shell;Console;Command line", ""),
            Entry::ours("files", "Files", "File manager;Folders", "inode/directory"),
            Entry::ours("settings", "Settings", "Preferences;Options", ""),
        ] {
            entries.insert(ours.id.clone(), Some(ours));
        }
        let mut all: Vec<_> = entries.into_values().flatten().map(Arc::new).collect();
        all.sort_by_key(|it| it.name.to_lowercase());
        let (helpers, all) = all.into_iter().partition(|it| it.is_helper);
        Self {
            all,
            helpers,
            android: android_apps::all(),
            language,
            sources,
            loaded: Instant::now(),
        }
    }

    /// Read them again if apps were installed or removed.
    pub fn refresh(&mut self, ctx: &Context) {
        if self
            .sources
            .iter()
            .any(|(path, time)| modified(path) != *time)
        {
            *self = Self::load(self.language.clone());
            pictures::retry(ctx);
        }
    }

    /// Sorted by name.
    pub fn all(&self) -> &[Arc<Entry>] {
        &self.all
    }

    /// All that may open files.
    pub fn openers(&self) -> impl Iterator<Item = &Arc<Entry>> {
        self.all.iter().chain(&self.helpers)
    }

    pub fn get(&self, id: &str) -> Option<&Arc<Entry>> {
        self.all.iter().chain(&self.android).find(|it| it.id == id)
    }

    /// The installed app that a file in any folder stands for, such as `firefox.desktop`. What is
    /// in it doesn't matter: it may be from anywhere.
    pub fn of_file(&self, path: &Path) -> Option<&Arc<Entry>> {
        let id = path.file_name()?.to_str()?.strip_suffix(".desktop")?;
        self.all.iter().find(|it| it.id == id)
    }

    /// The app a window belongs to. Windows with the same id are of one app, even if there is no
    /// entry for it.
    pub fn app_of(&self, window: &Window) -> (String, Option<&Arc<Entry>>) {
        let entry = self.of_window(&window.app_id);
        let id = match entry {
            Some(entry) => entry.id.clone(),
            None if window.app_id.is_empty() => format!("window {}", window.id),
            None => window.app_id.clone(),
        };
        (id, entry)
    }

    /// By the app id of a window.
    pub fn of_window(&self, app_id: &str) -> Option<&Arc<Entry>> {
        let same = |id: &str| id.eq_ignore_ascii_case(app_id);
        let last = |id: &str| id.rfind('.').map_or(0, |dot| dot + 1);
        let last_part = &app_id[last(app_id)..];
        // Only our own windows are called `files` and such.
        let linux = || self.all.iter().filter(|it| it.command.is_some());
        self.get(app_id)
            .or_else(|| linux().find(|it| same(&it.window_class) || same(&it.id)))
            .or_else(|| linux().find(|it| it.id[last(&it.id)..].eq_ignore_ascii_case(last_part)))
            .filter(|_| !app_id.is_empty())
    }
}

/// What starts along with the desktop.
pub fn autostart() -> Vec<Entry> {
    let home = account::current().map(|it| it.home).unwrap_or_default();
    let mut entries = BTreeMap::new();
    let (keys, sources) = ([String::new()], &mut Vec::new());
    let folder = host_path("/etc/xdg/autostart");
    read_folder(folder, "", &keys, sources, &mut entries);
    // The others are services of other desktops.
    entries.retain(|id, _| id.contains("Fcitx"));
    let folder = host_path(&format!("{home}/.config/autostart"));
    read_folder(folder, "", &keys, sources, &mut entries);
    entries.into_values().flatten().collect()
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

/// `prefix`: the names of the folders it is in, which are part of the ids.
fn read_folder(
    path: PathBuf,
    prefix: &str,
    keys: &[String],
    sources: &mut Vec<(PathBuf, Option<SystemTime>)>,
    entries: &mut BTreeMap<String, Option<Entry>>,
) {
    for file in fs::read_dir(&path).into_iter().flatten().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        if let Some(id) = name
            .strip_suffix(".desktop")
            .filter(|it| !TOOLS.contains(it))
        {
            let id = format!("{prefix}{id}");
            let host = host_path(&file.path().to_string_lossy());
            let entry = fs::read(&host).ok().and_then(|text| {
                let entry = read_entry(&String::from_utf8_lossy(&text), keys)?;
                Some(Entry {
                    id: id.clone(),
                    file: host,
                    ..entry
                })
            });
            entries.insert(id, entry);
            sources.push((file.path(), modified(&file.path())));
        } else if file.path().is_dir() {
            let prefix = format!("{prefix}{name}-");
            read_folder(file.path(), &prefix, keys, sources, entries);
        }
    }
    sources.push((path.clone(), modified(&path)));
}

/// `None` if it isn't an app to show. `keys`: see `Language::keys`.
fn read_entry(text: &str, keys: &[String]) -> Option<Entry> {
    let mut groups: Vec<(&str, HashMap<&str, &str>)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|it| it.strip_suffix(']')) {
            groups.push((name, HashMap::new()));
        } else if let (Some((key, value)), Some((_, group))) =
            (line.split_once('='), groups.last_mut())
        {
            group.insert(key.trim_end(), value.trim_start());
        }
    }
    let group = |name: &str| groups.iter().find(|(it, _)| *it == name).map(|(_, it)| it);
    let main = group("Desktop Entry")?;
    let text = |key: &str| main.get(key).copied().unwrap_or_default();
    let is = |key: &str| text(key) == "true";
    let here = |key: &str| list(text(key)).iter().any(|it| it == "LocalDesktop");

    let shown = text("Type") == "Application"
        && !is("Hidden")
        && text("X-GNOME-Autostart-enabled") != "false"
        && (here("OnlyShowIn") || !main.contains_key("OnlyShowIn"))
        && !here("NotShowIn")
        // Pages of Xfce's settings.
        && !text("Categories").contains("X-XFCE-SettingsDialog")
        && main.get("TryExec").is_none_or(|it| find_program(it).is_some());
    // In English too.
    let mut keywords = Vec::new();
    for key in ["Keywords", "GenericName", "Name"] {
        keywords.extend(list(text(key)));
        keywords.extend(list(translated(main, key, keys).unwrap_or_default()));
    }
    let actions = list(text("Actions")).into_iter().filter_map(|id| {
        let action = group(&format!("Desktop Action {id}"))?;
        let name = *action.get("Name")?;
        // This one is known by its name.
        let name = match is_new_window(name) {
            true => name,
            false => translated(action, "Name", keys)?,
        };
        Some((unescape(name), unescape(action.get("Exec")?)))
    });
    shown.then_some(())?;
    Some(Entry {
        name: unescape(translated(main, "Name", keys)?),
        icon: unescape(text("Icon")),
        keywords,
        mime_types: list(text("MimeType")),
        command: Some(unescape(main.get("Exec")?)),
        window_class: unescape(text("StartupWMClass")),
        actions: actions.collect(),
        in_terminal: is("Terminal"),
        is_terminal: text("Categories").contains("TerminalEmulator"),
        folder: unescape(text("Path")),
        is_helper: is("NoDisplay"),
        ..Default::default()
    })
}

fn translated<'a>(group: &HashMap<&str, &'a str>, key: &str, keys: &[String]) -> Option<&'a str> {
    let mut keys = keys.iter().map(|it| format!("{key}{it}"));
    keys.find_map(|it| group.get(&*it).copied())
}

fn list(value: &str) -> Vec<String> {
    let parts = value.split(';').map(str::trim).filter(|it| !it.is_empty());
    parts.map(unescape).collect()
}

fn unescape(value: &str) -> String {
    let mut text = String::new();
    let mut chars = value.chars();
    while let Some(next) = chars.next() {
        match (next, if next == '\\' { chars.next() } else { None }) {
            ('\\', Some('s')) => text.push(' '),
            ('\\', Some('n')) => text.push('\n'),
            ('\\', Some('t')) => text.push('\t'),
            ('\\', Some('r')) => text.push('\r'),
            ('\\', Some(other @ ('\\' | ';'))) => text.push(other),
            ('\\', Some(other)) => text.extend(['\\', other]),
            _ => text.push(next),
        }
    }
    text
}

/// The words of `Exec`, like a shell takes them: many use more than the double quotes they should.
fn split(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut chars = command.chars().peekable();
    while let Some(next) = chars.next() {
        match (next, quote) {
            ('"' | '\'', None) => {
                quote = Some(next);
                word.get_or_insert_default();
            }
            (_, Some(mark)) if next == mark => quote = None,
            (' ' | '\t', None) => words.extend(word.take()),
            ('\\', None) => word.get_or_insert_default().extend(chars.next()),
            ('\\', Some('"')) if chars.peek().is_some_and(|it| "\"\\`$".contains(*it)) => {
                word.get_or_insert_default().extend(chars.next());
            }
            _ => word.get_or_insert_default().push(next),
        }
    }
    words.extend(word);
    words
}

fn find_program(name: &str) -> Option<PathBuf> {
    let folders = ["/usr/local/bin", "/usr/bin"];
    let mut paths = folders
        .iter()
        .map(|folder| host_path(&format!("{folder}/{name}")));
    if name.starts_with('/') {
        Some(host_path(name)).filter(|it| it.is_file())
    } else {
        paths.find(|it| it.is_file())
    }
}

/// Browsers and other apps made of Chromium have a sandbox, which can't work in PRoot.
fn has_sandbox(program: &str) -> bool {
    let has_helper = |path: &Path| {
        let mut folders = path.ancestors().skip(1).take(2);
        folders.any(|it| it.join("chrome-sandbox").exists())
    };
    let Some(path) = find_program(program) else {
        return false;
    };
    if has_helper(&path) {
        return true;
    }
    // It may be a script or a small program that starts the real one.
    let small = fs::metadata(&path).is_ok_and(|it| it.len() < 1 << 20);
    let content = small.then(|| fs::read(&path).ok()).flatten();
    let content = String::from_utf8_lossy(content.as_deref().unwrap_or_default()).into_owned();
    let ends = |it: char| it.is_whitespace() || it.is_control() || "\"'`=:;(){}$".contains(it);
    let mut paths = content
        .split(ends)
        .filter(|it| it.starts_with('/') && it.len() < 256);
    paths.any(|it| has_helper(&host_path(it)))
}
