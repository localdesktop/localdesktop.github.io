//! What pacman knows about packages: those that are installed, those that there are, and what is new.
//! All of this takes a while.

use super::{
    apps,
    process::arch,
    setup::{is_needed, package_name, package_records, pacman::parse_size},
};
use crate::android::desktop::session::quote;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    process::Output,
    time::Duration,
};

/// Who needs one of these shows a window. Nothing else in the databases tells.
#[rustfmt::skip]
const GRAPHICAL: [&str; 24] = [
    "gtk", "qt5", "qt6", "sdl", "libxft", "libxcursor", "libxkbcommon", "fltk", "wxwidgets",
    "electron", "webkit", "kirigami", "kio", "libadwaita", "granite", "glfw", "glut", "motif",
    "java-runtime", "pyqt", "pyside", "vte", "hicolor-icon-theme", "desktop-file-utils",
];
/// But not if its name starts like this, or its description has one of these words.
const PARTS: [&str; 14] = [
    "lib", "python", "perl-", "ruby-", "qt5", "qt6", "xorg-", "xf86-", "jre", "jdk", "gst-",
    "vulkan-", "ttf-", "otf-",
];
#[rustfmt::skip]
const PART_WORDS: [&str; 9] = [
    "library", "libraries", "plugin", "plug-in", "bindings", "theme", "module", "applet", "daemon",
];

#[derive(Default)]
pub struct Installed {
    pub version: String,
    pub about: String,
    /// The ids of its `.desktop` files.
    pub entries: Vec<String>,
}

/// By their names.
pub fn installed() -> HashMap<String, Installed> {
    let records = fs::read_dir(package_records()).into_iter().flatten();
    let read = |record: fs::DirEntry| {
        let record_name = record.file_name().into_string().ok()?;
        let name = package_name(&record_name)?;
        let files = fs::read(record.path().join("files")).ok()?;
        let files = String::from_utf8_lossy(&files);
        let entries = files.lines().filter_map(|line| {
            let id = line.strip_prefix("usr/share/applications/")?;
            Some(id.strip_suffix(".desktop")?.replace('/', "-"))
        });
        let entries: Vec<_> = entries.collect();
        let about = match entries.is_empty() {
            true => String::new(),
            false => fs::read_to_string(record.path().join("desc")).unwrap_or_default(),
        };
        let mut about = about.lines().skip_while(|it| *it != "%DESC%");
        let package = Installed {
            version: record_name[name.len() + 1..].into(),
            about: describe(name, about.nth(1).unwrap_or_default()),
            entries,
        };
        Some((name.to_string(), package))
    };
    records.flatten().filter_map(read).collect()
}

/// `about` is what the package says itself.
fn describe(package: &str, about: &str) -> String {
    match package {
        // Only "Document Viewer".
        "okular" => "Reads PDFs, writes on them and signs them",
        _ => about,
    }
    .into()
}

pub struct Package {
    pub name: String,
    pub about: String,
    /// In bytes, with all it needs that isn't installed.
    pub download: u64,
}

impl Package {
    /// How well it fits what someone types, best first.
    pub fn rank(&self, words: &[&str]) -> Option<(bool, bool, bool, usize)> {
        let (name, about) = (&self.name, self.about.to_lowercase());
        let first = *words.first()?;
        let fits = |it: &&str| name.contains(it) || about.contains(it);
        let (other, inside) = (name != first, !name.starts_with(first));
        let rank = (other, inside, !name.contains(first), name.len());
        words.iter().all(fits).then_some(rank)
    }
}

/// What the databases say about a package.
#[derive(Default)]
struct Record<'a> {
    name: &'a str,
    about: &'a str,
    provides: &'a str,
    needs: &'a str,
    download: u64,
}

/// The names in a list such as `gtk3  libfoo.so=1-64  qt6-base>=6.5`.
fn names(list: &str) -> impl Iterator<Item = &str> {
    let list = list.split_whitespace().filter(|it| *it != "None");
    list.filter_map(|it| it.split(['<', '=', '>']).next())
}

/// All apps of the repositories.
pub fn available() -> Vec<Package> {
    let list = pacman("pacman -Si").map(|it| it.stdout).unwrap_or_default();
    let list = String::from_utf8_lossy(&list);
    let mut records: Vec<Record> = Vec::new();
    for line in list.lines() {
        let Some((key, value)) = line.split_once(" : ") else {
            continue;
        };
        if key.trim_end() == "Name" {
            records.push(Record {
                name: value,
                ..Default::default()
            });
        }
        let Some(record) = records.last_mut() else {
            continue;
        };
        match key.trim_end() {
            "Description" => record.about = value,
            "Provides" => record.provides = value,
            "Depends On" => record.needs = value,
            "Download Size" => record.download = parse_size(value),
            _ => {}
        }
    }
    let mut owners = HashMap::new();
    for (index, record) in records.iter().enumerate() {
        for name in names(record.provides) {
            owners.entry(name).or_insert(index);
        }
    }
    let all = records.iter().enumerate();
    owners.extend(all.map(|(index, it)| (it.name, index)));
    let installed = installed();

    let is_app = |record: &&Record| {
        let (name, about) = (record.name, record.about.to_lowercase());
        let is_part = PARTS.iter().any(|it| name.starts_with(it)) && !name.starts_with("libre")
            || PART_WORDS.iter().any(|it| about.contains(it));
        let is_graphical = |it: &str| GRAPHICAL.iter().any(|part| it.contains(part));
        !is_part && names(record.needs).any(is_graphical)
    };
    let package = |record: &Record| {
        let mut download = 0;
        let mut seen = HashSet::new();
        let mut open = vec![record.name];
        while let Some(record) = open.pop().and_then(|it| owners.get(it)) {
            let record = &records[*record];
            if seen.insert(record.name) && !installed.contains_key(record.name) {
                download += record.download;
                open.extend(names(record.needs));
            }
        }
        Package {
            name: record.name.into(),
            about: describe(record.name, record.about),
            download,
        }
    };
    records.iter().filter(is_app).map(package).collect()
}

/// What goes together with a package: what needs it, and what only these needed. Nothing if it has to
/// stay.
pub fn goes_with(package: &str) -> Option<Vec<String>> {
    let command = format!("pacman -Rscp --print-format %n {}", quote(package));
    let list = pacman(&command).ok()?;
    let all = String::from_utf8_lossy(&list.stdout);
    let all: Vec<_> = all.lines().map(String::from).collect();
    let may_go = list.status.success() && !all.iter().any(|it| is_needed(it));
    may_go.then(|| all.into_iter().filter(|it| it != package).collect())
}

pub struct Updates {
    pub count: usize,
    /// In bytes, without those of `aur`.
    pub download: u64,
    /// The apps of our list that the repositories don't have.
    pub aur: Vec<&'static str>,
}

/// Looked up in databases of their own: with new ones in the real place, the next package would
/// need parts that aren't upgraded yet.
pub fn updates() -> Option<Updates> {
    let list = pacman(
        "set -e
        db=/var/cache/localdesktop-updates
        mkdir -p $db
        rm -f $db/db.lck
        ln -sfn /var/lib/pacman/local $db/local
        cp -pur /var/lib/pacman/sync $db/
        pacman -Sy --dbpath $db --logfile /dev/null >&2
        pacman -Sup --dbpath $db --ask 4 --assume-installed qt6-webengine --print-format '%n %s'",
    );
    let list = list.ok().filter(|it| it.status.success())?;
    let list = String::from_utf8_lossy(&list.stdout);
    let sizes = list
        .lines()
        .filter_map(|it| it.split_once(' ')?.1.parse::<u64>().ok());
    let aur = outdated().unwrap_or_else(|error| {
        log::warn!("Failed to look up the last versions: {error}");
        Vec::new()
    });
    Some(Updates {
        count: sizes.clone().count() + aur.len(),
        download: sizes.sum(),
        aur,
    })
}

fn outdated() -> reqwest::Result<Vec<&'static str>> {
    let installed = installed();
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?;
    let ours = apps::all().filter(|it| installed.contains_key(it.id));
    let (aur, others): (Vec<_>, Vec<_>) = ours.partition(|it| it.is_from_aur());
    let mut old = vec![];
    for app in others {
        if app.id == apps::BLENDER {
            // The same as in `apps/blender.sh`.
            let last = "https://hydra.nixos.org/job/nixpkgs/unstable/blender.aarch64-linux";
            let request = client.get(format!("{last}/latest-finished"));
            let request = request.header(reqwest::header::ACCEPT, "application/json");
            let answer = request.send()?.error_for_status()?.text()?;
            let answer: Value = serde_json::from_str(&answer).unwrap_or_default();
            let name = answer["nixname"].as_str().unwrap_or_default();
            let version = name.strip_prefix("blender-");
            if version.is_some_and(|it| !installed[app.id].version.starts_with(it)) {
                old.push(app.id);
            }
            continue;
        }
        let Some(craft) = app.craft() else { continue };
        let last = format!("https://github.com/storytold/{craft}/releases/latest");
        // It leads to the page of that one, whose name ends with the version.
        let answer = client.head(last).send()?.error_for_status()?;
        let version = answer.url().path().rsplit('v').next().unwrap_or_default();
        if !installed[app.id].version.starts_with(version) {
            old.push(app.id);
        }
    }
    let names: Vec<_> = aur.iter().map(|it| ("arg[]", it.id)).collect();
    if names.is_empty() {
        return Ok(old);
    }
    let request = client
        .get("https://aur.archlinux.org/rpc/v5/info")
        .query(&names);
    let answer = request.send()?.error_for_status()?.text()?;
    let answer: Value = serde_json::from_str(&answer).unwrap_or_default();
    let is_old = |id: &&str| {
        let results = answer["results"].as_array().into_iter().flatten();
        let mut versions = results
            .filter(|it| it["Name"] == **id)
            .map(|it| &it["Version"]);
        versions.any(|it| *it != *installed[*id].version)
    };
    old.extend(names.into_iter().map(|it| it.1).filter(is_old));
    Ok(old)
}

/// This only reads, so it can run next to another one.
fn pacman(command: &str) -> io::Result<Output> {
    let output = arch(command, None).output()?;
    let errors = String::from_utf8_lossy(&output.stderr);
    errors.lines().for_each(|line| log::debug!("{line}"));
    Ok(output)
}
