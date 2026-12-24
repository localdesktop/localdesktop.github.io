//! The language of Linux apps and the formats of their numbers and dates, which are Android's.

use std::fs;

use android_activity::AndroidApp;

use super::pictures::host_path;
use crate::android::{proot::process::arch, utils::ndk::ask_java};

const ENGLISH: &str = "en_US";
const FORMATS: [&str; 6] = [
    "LC_COLLATE",
    "LC_MEASUREMENT",
    "LC_MONETARY",
    "LC_NUMERIC",
    "LC_PAPER",
    "LC_TIME",
];

/// As Linux calls them, such as `de_DE` and `sr_RS@latin`.
#[derive(Clone, PartialEq)]
pub struct Language {
    pub words: String,
    formats: String,
}

impl Language {
    /// `in_english`: only the formats are Android's.
    pub fn of(android_app: &AndroidApp, in_english: bool) -> Self {
        let names = ask_java(android_app, "Bridges", "languages", |_| Ok(vec![]));
        let names = names.unwrap_or_default();
        let [exact, simple, region, language] = {
            let mut names = names.split(',');
            [(); 4].map(|_| names.next().unwrap_or_default())
        };
        let words = known([exact, simple, language]).unwrap_or(ENGLISH);
        let formats = known([exact, simple, region]).unwrap_or(words);
        let keeps = !in_english || words.starts_with("en_");
        Self {
            words: if keeps { words } else { ENGLISH }.into(),
            formats: formats.into(),
        }
    }

    /// What `.desktop` files have behind the key of a text, the best first.
    pub fn keys(&self) -> [String; 5] {
        let (name, script) = match self.words.split_once('@') {
            Some((name, script)) => (name, format!("@{script}")),
            None => (&*self.words, String::new()),
        };
        let short = name.split('_').next().unwrap_or_default();
        [
            format!("[{name}{script}]"),
            format!("[{name}]"),
            format!("[{short}{script}]"),
            format!("[{short}]"),
            String::new(),
        ]
    }

    /// Commands for the user's shell. The first time in a language this takes seconds.
    pub fn script(&self) -> String {
        let (words, formats) = (build(&self.words), build(&self.formats));
        let formats = FORMATS.map(|it| format!("{it}={formats}")).join(" ");
        // The user's own file wins: Arch's `locale.sh` reads it if there is no `LANG`. A shell that
        // runs already doesn't find a new one, and complains, but what it starts does.
        format!("[ -r ~/.config/locale.conf ] || export LANG={words} {formats} 2>/dev/null\n")
    }
}

/// The first of these that Linux knows.
fn known(names: [&str; 3]) -> Option<&str> {
    let is_known = |it: &&str| host_path(&format!("/usr/share/i18n/locales/{it}")).is_file();
    names.into_iter().find(is_known)
}

/// Arch only comes with the sources of most. Once one is in `locale.gen`, updates build it again.
fn build(name: &str) -> String {
    let full = match name.split_once('@') {
        Some((name, script)) => format!("{name}.UTF-8@{script}"),
        None => format!("{name}.UTF-8"),
    };
    let line = format!("{full} UTF-8");
    let list = fs::read_to_string(host_path("/etc/locale.gen")).unwrap_or_default();
    if list.lines().any(|it| it.trim_end() == line) {
        return full;
    }
    let command =
        format!("localedef -c -i {name} -f UTF-8 {full} && echo '{line}' >> /etc/locale.gen");
    match arch(&command, None).output() {
        Ok(output) if output.status.success() => full,
        failed => {
            log::error!("Failed to build {full}: {failed:?}");
            "C.UTF-8".into()
        }
    }
}
