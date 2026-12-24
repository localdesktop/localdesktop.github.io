//! What was copied lately, here and in Android, to paste it again.

use std::{
    fs,
    path::PathBuf,
    sync::{
        mpsc::{channel, Sender},
        Arc,
    },
    thread,
};

use super::{
    apps::files::name,
    server::Content,
    settings::{load, save},
};
use crate::{
    android::{
        clipboard::FILES,
        proot::account::{current, owner_record},
    },
    core::config::arch_fs_root,
};

const NAME: &str = "localdesktop-clipboard";
const MOST: usize = 50;
/// In bytes.
const MAX_SIZE: usize = 32 * 1024 * 1024;
/// How many characters of a text can be found.
const MAX_WORDS: usize = 4000;

#[derive(Clone)]
pub struct Entry {
    pub id: u64,
    pub content: Arc<Content>,
    /// It stays, also when the app is restarted.
    pub pinned: bool,
    /// What it says, or the names of its files, in one line.
    pub words: Arc<str>,
}

pub struct History {
    /// The newest first.
    entries: Vec<Entry>,
    last: u64,
    /// Saves what is pinned, one after the other.
    saver: Sender<Vec<Arc<Content>>>,
}

impl History {
    pub fn load() -> Self {
        let (saver, pinned) = channel::<Vec<Arc<Content>>>();
        thread::spawn(move || {
            for pinned in pinned {
                let pinned: Vec<_> = pinned.iter().map(Arc::as_ref).collect();
                save(NAME, &pinned);
            }
        });
        let mut history = Self {
            entries: Vec::new(),
            last: 0,
            saver,
        };
        for content in load::<Vec<Content>>(NAME) {
            let entry = history.entry(content.into(), true);
            history.entries.push(entry);
        }
        let kept: Vec<_> = history.entries.iter().filter_map(copies).collect();
        thread::spawn(move || {
            let home = current().map(|it| it.home).unwrap_or_default();
            let copies = fs::read_dir(format!("{}{home}/{FILES}", arch_fs_root()));
            let copies = copies.into_iter().flatten().flatten().map(|it| it.path());
            copies
                .filter(|it| it.is_dir() && !kept.contains(it))
                .for_each(delete);
        });
        history
    }

    fn entry(&mut self, content: Arc<Content>, pinned: bool) -> Entry {
        self.last += 1;
        let words = match &content.files[..] {
            [] => {
                let start = content.text.trim_start().chars().take(MAX_WORDS);
                let start: String = start.collect();
                start.split_whitespace().collect::<Vec<_>>().join(" ")
            }
            files => files
                .iter()
                .map(|it| name(it))
                .collect::<Vec<_>>()
                .join(", "),
        };
        Entry {
            id: self.last,
            content,
            pinned,
            words: words.into(),
        }
    }

    /// This was copied just now.
    pub fn add(&mut self, content: Arc<Content>) {
        if content.is_empty() || content.secret || content.cut {
            return;
        }
        let known = self.entries.iter().position(|it| {
            let Content {
                text,
                files,
                picture,
                ..
            } = &*it.content;
            (text, files, picture) == (&content.text, &content.files, &content.picture)
        });
        let pinned = known.is_some_and(|at| self.entries.remove(at).pinned);
        let entry = self.entry(content, pinned);
        if copies(&entry).is_some() {
            // They take a lot of space, so only the last ones stay.
            self.remove(|it| !it.pinned && copies(it).is_some());
        }
        self.entries.insert(0, entry);
        let pinned = self.entries.iter().filter(|it| it.pinned);
        let mut size: usize = pinned.clone().map(|it| it.content.size()).sum();
        let mut count = pinned.count();
        self.remove(|it| {
            // One that is too large doesn't push out the others.
            let fits = count < MOST && size + it.content.size() <= MAX_SIZE;
            if fits && !it.pinned {
                count += 1;
                size += it.content.size();
            }
            !fits && !it.pinned
        });
    }

    /// Those with these words, the newest first.
    pub fn find(&self, words: &str) -> impl Iterator<Item = &Entry> {
        let words = words.trim().to_lowercase();
        let entries = self.entries.iter();
        entries.filter(move |it| it.words.to_lowercase().contains(&words))
    }

    /// Returns what is gone.
    pub fn remove(&mut self, mut gone: impl FnMut(&Entry) -> bool) -> Vec<Arc<Content>> {
        let gone: Vec<_> = self.entries.extract_if(.., |it| gone(it)).collect();
        if gone.iter().any(|it| it.pinned) {
            self.save();
        }
        let folders: Vec<_> = gone.iter().filter_map(copies).collect();
        if !folders.is_empty() {
            thread::spawn(|| folders.into_iter().for_each(delete));
        }
        gone.into_iter().map(|it| it.content).collect()
    }

    pub fn toggle_pin(&mut self, id: u64) {
        if let Some(entry) = self.entries.iter_mut().find(|it| it.id == id) {
            entry.pinned = !entry.pinned;
            self.save();
        }
    }

    fn save(&self) {
        let pinned = self.entries.iter().filter(|it| it.pinned);
        let _ = self
            .saver
            .send(pinned.map(|it| it.content.clone()).collect());
    }
}

/// The folder with its files on Android, if we copied them from there: see `AndroidClip`.
fn copies(entry: &Entry) -> Option<PathBuf> {
    let folder = entry.content.files.first()?.parent()?;
    let is_ours = folder.parent()?.ends_with(FILES);
    let host = format!("{}{}", arch_fs_root(), folder.display());
    is_ours.then(|| host.into())
}

fn delete(folder: PathBuf) {
    let _ = fs::remove_file(owner_record(&folder));
    if let Err(error) = fs::remove_dir_all(&folder) {
        log::warn!("Failed to delete files from the clipboard: {error}");
    }
}
