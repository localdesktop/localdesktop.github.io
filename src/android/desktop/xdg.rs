//! Files in the user's home that tell Linux apps about folders and favorite apps. They belong to
//! the user, so only the line that changes is ours.

use std::{fs, io};

use super::{
    apps::files::{Linux, PLACES},
    settings::replace,
};

const FOLDERS: &str = ".config/user-dirs.dirs";
/// What the file calls `PLACES`.
const NAMES: [&str; 6] = [
    "DESKTOP",
    "DOCUMENTS",
    "DOWNLOAD",
    "MUSIC",
    "PICTURES",
    "VIDEOS",
];

/// Write what is missing: the folders that Files shows, and Android in the file dialog of GTK.
pub fn set_up(linux: &Linux) {
    let folders = NAMES.iter().zip(PLACES);
    let folders = folders.map(|(name, (folder, _))| format!("XDG_{name}_DIR=\"$HOME/{folder}\"\n"));
    let android = format!("file://{}\n", linux.shared[0].display());
    for (name, text) in [
        (FOLDERS, folders.collect()),
        (".config/gtk-3.0/bookmarks", android),
    ] {
        let host = linux.content(&linux.home.join(name));
        if !host.exists() {
            report(name, replace(&host, text));
        }
    }
}

/// `folder`: its path from the user's home.
pub fn set_desktop(linux: &Linux, folder: &str) {
    let mut path = String::new();
    if !folder.starts_with('/') {
        path += "$HOME/";
    }
    for letter in folder.chars() {
        if "\"\\$`".contains(letter) {
            path.push('\\');
        }
        path.push(letter);
    }
    set_up(linux);
    change(
        linux,
        FOLDERS,
        "",
        "XDG_DESKTOP_DIR",
        &format!("\"{path}\""),
    );
}

/// Files of this type open with this app from now on.
pub fn set_app(linux: &Linux, mime: &str, id: &str) {
    let (file, group) = (".config/mimeapps.list", "[Default Applications]");
    change(linux, file, group, mime, &format!("{id}.desktop"));
}

fn change(linux: &Linux, name: &str, group: &str, key: &str, value: &str) {
    let host = linux.content(&linux.home.join(name));
    let write = || {
        let text = match fs::read_to_string(&host) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            text => text?,
        };
        replace(&host, with(&text, group, key, value))
    };
    report(name, write());
}

fn report(name: &str, result: io::Result<()>) {
    if let Err(error) = result {
        log::warn!("Failed to write {name}: {error}");
    }
}

/// `text` with this line in it, below `group` if that isn't empty.
fn with(text: &str, group: &str, key: &str, value: &str) -> String {
    let line = format!("{key}={value}");
    let mut lines: Vec<&str> = text.lines().collect();
    if !group.is_empty() && !lines.iter().any(|it| it.trim() == group) {
        lines.push(group);
    }
    let start = lines.iter().position(|it| it.trim() == group);
    let start = start.filter(|_| !group.is_empty()).map_or(0, |it| it + 1);
    let mut inside = lines[start..].iter().take_while(|it| !it.starts_with('['));
    let old = inside.position(|it| it.split_once('=').is_some_and(|(it, _)| it.trim() == key));
    match old {
        Some(at) => lines[start + at] = &line,
        None => lines.insert(start, &line),
    }
    lines.join("\n") + "\n"
}
