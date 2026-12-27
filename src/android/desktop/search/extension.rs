//! What people add to search. The manual says how: see `writing-a-search-extension`.

use std::{collections::BTreeMap, fs, path::PathBuf, time::SystemTime};

use serde::{Deserialize, Serialize};

use super::{store, Icon};
use crate::android::desktop::{apps::files::Linux, settings::Settings};

/// In the user's home.
pub const FOLDER: &str = ".local/share/localdesktop/extensions";
/// What it is, in its folder.
pub const ABOUT: &str = "extension.json";

/// Read from `extension.json`.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Extension {
    /// The name of its folder, or of its file without `.tsv`.
    #[serde(skip)]
    pub id: String,
    /// Its folder or file in Linux.
    #[serde(skip)]
    pub path: PathBuf,
    /// One that comes with the app: it has no files.
    #[serde(skip)]
    pub is_ours: bool,
    /// Its version, if it is from the store.
    #[serde(skip)]
    pub installed: Option<String>,
    /// What is wrong with it.
    #[serde(skip)]
    pub problem: Option<String>,
    #[serde(skip)]
    pub is_off: bool,
    /// What the user filled in.
    #[serde(skip)]
    pub answers: BTreeMap<String, String>,
    pub name: String,
    pub about: String,
    pub icon: Icon,
    /// Typed before a space to ask only this one.
    pub keyword: String,
    /// It is also asked without the keyword.
    pub everywhere: bool,
    /// A table, or a folder with pictures. Empty if that is all there is.
    pub data: Option<PathBuf>,
    /// The program to ask.
    pub run: String,
    /// Packages of Arch Linux.
    pub needs: Vec<String>,
    pub options: Vec<Question>,
    pub author: String,
    pub source: String,
    pub license: String,
}

/// Something to ask the user for.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Question {
    pub name: String,
    pub title: String,
    pub secret: bool,
}

/// What the user changed about one.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Changes {
    pub off: bool,
    pub keyword: Option<String>,
    pub options: BTreeMap<String, String>,
}

impl Extension {
    fn emoji() -> Self {
        Self {
            id: "emoji".into(),
            is_ours: true,
            name: "Emoji".into(),
            icon: String::from("😀").into(),
            keyword: "emoji".into(),
            everywhere: true,
            data: Some("emoji.tsv".into()),
            author: "Unicode".into(),
            license: "Unicode-3.0".into(),
            ..Self::default()
        }
    }

    /// `None` if this file is something else.
    fn read(linux: &Linux, name: &str) -> Option<Self> {
        if name.starts_with('.') {
            return None;
        }
        let path = linux.real(&linux.home.join(FOLDER).join(name));
        if !linux.host_of(&path).is_dir() {
            let id = name.strip_suffix(".tsv")?;
            return Some(Self {
                id: id.into(),
                path,
                name: id.into(),
                everywhere: true,
                data: Some("".into()),
                ..Self::default()
            });
        }
        let about = fs::read(linux.content(&path.join(ABOUT)));
        let read = match about {
            Ok(about) => serde_json::from_slice(&about),
            Err(_) => Ok(Self {
                data: Some("".into()),
                ..Self::default()
            }),
        };
        let mut it = read.unwrap_or_else(|error| Self {
            problem: Some(format!("{ABOUT}: {error}")),
            ..Self::default()
        });
        it.id = name.into();
        if it.name.is_empty() {
            it.name = name.into();
        }
        it.everywhere |= it.keyword.is_empty();
        it.icon = it.icon.within(&path);
        it.path = path;
        Some(it)
    }

    /// Whether it has a program of its own, which could do anything.
    pub fn is_program(&self) -> bool {
        !self.run.is_empty()
    }
}

/// All there are, by their names.
#[derive(Default)]
pub struct Extensions {
    pub all: Vec<Extension>,
    /// When something was added or removed last, and what the user changed.
    state: Option<(Option<SystemTime>, BTreeMap<String, Changes>)>,
}

impl Extensions {
    /// Read them again if something changed. Returns whether it did.
    pub fn refresh(&mut self, settings: &Settings) -> bool {
        let Some(linux) = Linux::new() else {
            return false;
        };
        let host = linux.content(&linux.home.join(FOLDER));
        let changed = fs::metadata(&host).and_then(|it| it.modified()).ok();
        let changes = &settings.extensions;
        let same = |(at, old): &(_, _)| *at == changed && old == changes;
        if self.state.as_ref().is_some_and(same) {
            return false;
        }
        self.state = Some((changed, changes.clone()));
        let installed = store::installed(&linux);
        let emoji = Extension::emoji();
        let mut all = BTreeMap::from([(emoji.id.clone(), emoji)]);
        for file in fs::read_dir(host).into_iter().flatten().flatten() {
            let found = Extension::read(&linux, &file.file_name().to_string_lossy());
            all.extend(found.map(|it| (it.id.clone(), it)));
        }
        for (id, it) in &mut all {
            it.installed = installed.get(id).cloned();
            if let Some(changes) = changes.get(id) {
                it.is_off = changes.off;
                it.answers = changes.options.clone();
                it.keyword = changes.keyword.clone().unwrap_or(it.keyword.clone());
            }
        }
        self.all = all.into_values().collect();
        self.all.sort_by_key(|it| it.name.to_lowercase());
        true
    }

    /// Also if only what is in a folder changed.
    pub fn reload(&mut self, settings: &Settings) {
        self.state = None;
        self.refresh(settings);
    }

    pub fn get(&self, id: &str) -> Option<&Extension> {
        self.all.iter().find(|it| it.id == id)
    }

    /// Those to ask.
    pub fn used(&self) -> impl Iterator<Item = &Extension> {
        self.all.iter().filter(|it| !it.is_off)
    }
}
