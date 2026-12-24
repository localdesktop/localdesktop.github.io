//! What kind of file something is, and which app opens it.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::Read,
    path::Path,
    sync::Arc,
};

use super::linux::Linux;
use crate::android::desktop::entries::{Entries, Entry};

const UNKNOWN: &str = "application/octet-stream";
const PLAIN: &str = "text/plain";
/// What bsdtar can take apart.
const ARCHIVES: [&str; 22] = [
    "zip", "tar", "gz", "tgz", "bz2", "tbz2", "tbz", "xz", "txz", "zst", "tzst", "7z", "rar",
    "iso", "deb", "rpm", "cpio", "jar", "apk", "cab", "lha", "lzh",
];
/// Everything else in `application/` that is made of lines of code.
const CODE: [&str; 9] = [
    "json",
    "javascript",
    "xml",
    "yaml",
    "toml",
    "sql",
    "x-shellscript",
    "x-php",
    "x-perl",
];

/// The shared MIME database of Linux.
pub struct Types {
    /// By extension or whole name, in lower case.
    names: HashMap<String, (u32, String)>,
    parents: HashMap<String, String>,
}

impl Types {
    pub fn load(linux: &Linux) -> Self {
        let read = |name| {
            let path = linux.content(&Path::new("/usr/share/mime").join(name));
            fs::read_to_string(path).unwrap_or_default()
        };
        let mut names = HashMap::<_, (u32, String)>::new();
        for line in read("globs2").lines() {
            let mut fields = line.split(':');
            let (Some(weight), Some(mime), Some(glob)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let name = glob.strip_prefix('*').unwrap_or(glob);
            let (Ok(weight), false) = (weight.parse(), name.contains(['*', '[', '?'])) else {
                continue;
            };
            let name = name.to_lowercase();
            if names.get(&name).is_none_or(|(it, _)| *it < weight) {
                names.insert(name, (weight, mime.to_string()));
            }
        }
        let parents = read("subclasses");
        let parents = parents.lines().filter_map(|it| it.split_once(' '));
        Self {
            names,
            parents: parents
                .map(|(it, parent)| (it.into(), parent.into()))
                .collect(),
        }
    }

    /// Going by its name alone.
    pub fn by_name(&self, name: &str) -> Option<&str> {
        let name = name.to_lowercase();
        let ends = name.match_indices('.').map(|(at, _)| &name[at..]);
        let found = std::iter::once(name.as_str()).chain(ends);
        let mut found = found.filter_map(|it| self.names.get(it));
        found.next().map(|(_, mime)| mime.as_str())
    }

    pub fn of(&self, linux: &Linux, path: &Path) -> String {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let sniff = || {
            let mut start = [0; 1024];
            let host = linux.content(path);
            // Reading from a pipe or a device could take forever.
            let mut file = File::open(host.is_file().then_some(host)?).ok()?;
            let length = file.read(&mut start).ok()?;
            let is_text = !start[..length].contains(&0);
            is_text.then_some(PLAIN)
        };
        self.by_name(&name).or_else(sniff).unwrap_or(UNKNOWN).into()
    }

    /// In words, such as "PNG image".
    pub fn describe(&self, linux: &Linux, mime: &str) -> String {
        let path = linux.content(Path::new(&format!("/usr/share/mime/{mime}.xml")));
        let text = fs::read_to_string(path).unwrap_or_default();
        let comment = text
            .split_once("<comment>")
            .and_then(|(_, it)| it.split_once("</comment>"));
        comment.map_or(mime, |(it, _)| it).into()
    }

    /// The type and what it is based on: a script is also plain text.
    fn with_parents<'a>(&'a self, mime: &'a str) -> Vec<&'a str> {
        let mut all = vec![mime];
        while let Some(parent) = self.parents.get(all[all.len() - 1]) {
            if all.contains(&parent.as_str()) {
                break;
            }
            all.push(parent);
        }
        if mime.starts_with("text/") && !all.contains(&PLAIN) {
            all.push(PLAIN);
        }
        all
    }

    /// The apps that open this type, the one the user prefers first.
    pub fn apps(&self, linux: &Linux, entries: &Entries, mime: &str) -> Vec<Arc<Entry>> {
        let mut apps: Vec<Arc<Entry>> = Vec::new();
        let mut add = |entry: &Arc<Entry>| {
            if !apps.iter().any(|it| it.id == entry.id) {
                apps.push(entry.clone());
            }
        };
        let folders = [
            linux.home.join(".config"),
            "/etc/xdg".into(),
            linux.home.join(".local/share/applications"),
            "/usr/local/share/applications".into(),
            "/usr/share/applications".into(),
        ];
        // What this desktop prefers comes before what is for all.
        let names = ["localdesktop-mimeapps.list", "mimeapps.list"];
        let lists = folders
            .iter()
            .flat_map(|it| names.map(|name| it.join(name)));
        let lists = lists.map(|it| fs::read_to_string(linux.content(&it)).unwrap_or_default());
        let lists: Vec<_> = lists.collect();
        for mime in self.with_parents(mime) {
            for list in &lists {
                let defaults = list
                    .split("[Default Applications]")
                    .nth(1)
                    .unwrap_or_default();
                let lines = defaults
                    .lines()
                    .skip(1)
                    .take_while(|it| !it.starts_with('['));
                let mut lines = lines.filter_map(|it| it.split_once('='));
                let names = lines
                    .find(|(it, _)| it.trim() == mime)
                    .map_or("", |(_, it)| it);
                for name in names.split(';') {
                    let id = name.trim().trim_end_matches(".desktop");
                    entries
                        .openers()
                        .filter(|it| it.id == id)
                        .for_each(&mut add);
                }
            }
            let able = |it: &&Arc<Entry>| it.mime_types.iter().any(|it| it == mime);
            entries.openers().filter(able).for_each(&mut add);
        }
        apps
    }
}

pub fn is_archive(name: &str) -> bool {
    let end = name.rsplit_once('.').map(|(_, end)| end.to_lowercase());
    end.is_some_and(|end| ARCHIVES.contains(&end.as_str()))
}

/// One compressed file, such as `log.gz`, but not `logs.tar.gz`.
pub fn is_single(name: &str) -> bool {
    let name = name.to_lowercase();
    let start = [".gz", ".bz2", ".xz", ".zst"]
        .iter()
        .find_map(|it| name.strip_suffix(it));
    start.is_some_and(|it| !it.ends_with(".tar"))
}

/// The symbol on the picture of a file.
pub fn symbol(name: &str, mime: Option<&str>) -> &'static str {
    let Some((group, kind)) = mime.and_then(|it| it.split_once('/')) else {
        return if is_archive(name) { "archive" } else { "" };
    };
    match group {
        _ if is_archive(name) => "archive",
        "image" => "picture",
        "audio" => "music",
        "video" => "video",
        "text" if matches!(kind, "plain" | "markdown" | "csv" | "x-log" | "x-readme") => "text",
        "text" => "code",
        _ if kind == "pdf" => "pdf",
        _ if CODE.iter().any(|it| kind.ends_with(it)) => "code",
        _ if kind == "x-desktop" || kind.contains("executable") || kind.contains("appimage") => {
            "play"
        }
        _ if kind.contains("document") || kind.contains("word") || kind == "rtf" => "text",
        _ => "",
    }
}
