//! An open folder, and what the user does in it.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::Instant,
};

use egui::{Key, Ui};

use super::{
    folder::{File, Folder, Listing, Search, Tools},
    linux::Linux,
    Sort, View,
};
use crate::android::bridges::{self, Bridge};

/// What Android wants before it shows a folder.
#[derive(Clone, Copy, PartialEq)]
pub enum Gate {
    Connect,
    Restart,
}

pub struct Renaming {
    pub path: PathBuf,
    pub name: String,
    /// The text field still has to get the focus.
    pub fresh: bool,
}

pub struct Tab {
    /// Tells it from the others.
    pub opened: Instant,
    pub place: PathBuf,
    pub back: Vec<PathBuf>,
    pub ahead: Vec<PathBuf>,
    folder: Folder,
    pub listing: Listing,
    /// The folder can be changed.
    pub writable: bool,
    pub gate: Option<Gate>,
    pub search: Option<String>,
    deeper: Option<Search>,
    pub typed_path: Option<String>,
    /// Sorted, and without those that shouldn't be seen.
    pub shown: Vec<File>,
    pub stale: bool,
    pub selected: HashSet<PathBuf>,
    /// Where the arrow keys go on from.
    pub cursor: Option<PathBuf>,
    /// The other end of what Shift selects.
    pub anchor: Option<PathBuf>,
    /// To select as soon as they are there.
    pub awaited: Vec<PathBuf>,
    /// Scroll to the cursor.
    pub reveal: bool,
    /// Taps select instead of open, after a long press.
    pub picking: bool,
    pub renaming: Option<Renaming>,
}

impl Tab {
    /// In a folder, or in that of a file, which gets selected.
    pub fn open(start: PathBuf, tools: &Tools) -> Self {
        // Android may not let us look at a stick yet.
        let is_volume = bridges::volumes().iter().any(|it| it.path == start);
        let is_folder = is_volume || tools.linux.content(&start).is_dir();
        let place = start
            .parent()
            .filter(|_| !is_folder)
            .unwrap_or(&start)
            .to_owned();
        Self {
            opened: Instant::now(),
            folder: Folder::open(&place, tools),
            listing: Ok(Vec::new()),
            writable: tools.linux.may_change(&place),
            gate: None,
            back: Vec::new(),
            ahead: Vec::new(),
            search: None,
            deeper: None,
            typed_path: None,
            shown: Vec::new(),
            stale: true,
            selected: HashSet::new(),
            cursor: None,
            anchor: None,
            awaited: (!is_folder).then_some(start).into_iter().collect(),
            place,
            reveal: false,
            picking: false,
            renaming: None,
        }
    }

    fn gate(&self, linux: &Linux) -> Option<Gate> {
        let volumes = bridges::volumes();
        let volume = volumes.iter().find(|it| self.place.starts_with(&it.path));
        if !Bridge::Files.is_on() && linux.is_shared(&linux.real(&self.place)) {
            Some(Gate::Connect)
        } else {
            volume.filter(|it| it.needs_restart).map(|_| Gate::Restart)
        }
    }

    /// Take in what threads found out.
    pub fn update(&mut self, tools: &Tools) {
        let gate = self.gate(&tools.linux);
        if std::mem::replace(&mut self.gate, gate) != gate {
            self.refresh(tools);
        }
        if tools.linux.is_unplugged(&self.place) {
            self.go(tools.linux.home.clone(), tools);
        }
        if let Some(listing) = self.folder.news() {
            self.listing = listing;
            self.stale = true;
        }
        self.stale |= self.deeper.as_mut().is_some_and(|it| it.update());
    }

    /// Find out what to show, and in which order.
    pub fn arrange(&mut self, view: &View) {
        if !std::mem::take(&mut self.stale) {
            return;
        }
        let words = self.search.as_deref().unwrap_or_default().to_lowercase();
        let files = self.listing.as_deref().unwrap_or_default().iter();
        let files = files.filter(|it| view.hidden_files || !it.is_dotfile());
        let files = files.filter(|it| it.name.to_lowercase().contains(&words));
        self.shown = files.cloned().collect();
        self.shown.sort_by(|a, b| {
            let order = match view.sort {
                Sort::Name => a.key.cmp(&b.key),
                Sort::Size => b.size.cmp(&a.size).then_with(|| a.key.cmp(&b.key)),
                Sort::Modified => b.modified.cmp(&a.modified).then_with(|| a.key.cmp(&b.key)),
            };
            let order = if view.backwards {
                order.reverse()
            } else {
                order
            };
            b.is_folder.cmp(&a.is_folder).then(order)
        });
        let deeper = self.deeper.iter().flat_map(|it| &it.found);
        self.shown.extend(deeper.cloned());

        let there: HashSet<_> = self.shown.iter().map(|it| &it.path).collect();
        let awaited = self.awaited.iter().filter(|it| there.contains(it));
        let awaited: HashSet<_> = awaited.cloned().collect();
        self.selected.retain(|it| there.contains(it));
        if !awaited.is_empty() {
            self.awaited.clear();
            self.cursor = self
                .shown
                .iter()
                .map(|it| &it.path)
                .find(|it| awaited.contains(*it))
                .cloned();
            self.anchor = self.cursor.clone();
            self.selected = awaited;
            self.reveal = true;
        } else if !words.is_empty() && self.selected.is_empty() {
            // So that Enter opens it.
            self.cursor = self.shown.first().map(|it| it.path.clone());
            self.selected.extend(self.cursor.clone());
        }
        self.picking &= !self.selected.is_empty();
    }

    /// Don't wait until the change is noticed.
    pub fn refresh(&mut self, tools: &Tools) {
        self.folder = Folder::open(&self.place, tools);
        if let Some(listing) = self.folder.news() {
            self.listing = listing;
        }
        self.stale = true;
    }

    fn show_folder(&mut self, path: PathBuf, tools: &Tools) {
        self.writable = tools.linux.may_change(&path);
        self.place = path;
        self.listing = Ok(Vec::new());
        self.stop_search();
        self.typed_path = None;
        self.renaming = None;
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.awaited.clear();
        // From the top again.
        self.reveal = true;
        self.shown.clear();
        self.refresh(tools);
    }

    pub fn go(&mut self, path: PathBuf, tools: &Tools) {
        self.stop_search();
        if path != self.place {
            self.back.push(self.place.clone());
            self.ahead.clear();
            self.show_folder(path, tools);
        }
    }

    /// Through the folders seen before.
    pub fn go_back(&mut self, back: bool, tools: &Tools) {
        let from = if back {
            &mut self.back
        } else {
            &mut self.ahead
        };
        if let Some(path) = from.pop() {
            let to = if back {
                &mut self.ahead
            } else {
                &mut self.back
            };
            to.push(self.place.clone());
            let last = self.place.clone();
            self.show_folder(path, tools);
            self.awaited.push(last);
        }
    }

    pub fn go_up(&mut self, tools: &Tools) {
        let above = self.place.parent().map(Path::to_owned);
        if let Some(above) = above.filter(|_| self.place != tools.linux.trash()) {
            let last = self.place.clone();
            self.go(above, tools);
            self.awaited.push(last);
        }
    }

    /// Show what has these words in its name. Without any, everything is there again.
    pub fn search_for(&mut self, words: String, dotfiles: bool, tools: &Tools) {
        self.deeper = (!words.is_empty())
            .then(|| Search::start(&self.place, words.to_lowercase(), dotfiles, tools));
        self.search = Some(words);
        self.selected.clear();
        self.reveal = true;
        self.stale = true;
    }

    pub fn stop_search(&mut self) {
        self.search = None;
        self.deeper = None;
        self.reveal = true;
        self.stale = true;
    }

    /// The selected files, in the order they are shown.
    pub fn selection(&self) -> Vec<File> {
        let selected = self
            .shown
            .iter()
            .filter(|it| self.selected.contains(&it.path));
        selected.cloned().collect()
    }

    /// Its place among the files that are shown.
    pub fn index_of(&self, path: &Option<PathBuf>) -> Option<usize> {
        let path = path.as_ref()?;
        self.shown.iter().position(|it| it.path == *path)
    }

    pub fn select_only(&mut self, path: &Path) {
        self.selected = HashSet::from([path.to_owned()]);
        self.cursor = Some(path.to_owned());
        self.anchor = self.cursor.clone();
    }

    /// Everything between the last one that was chosen alone and this one.
    pub fn select_to(&mut self, path: &Path) {
        let place = Some(path.to_owned());
        let (from, to) = (self.index_of(&self.anchor), self.index_of(&place));
        let (Some(from), Some(to)) = (from, to) else {
            return self.select_only(path);
        };
        let range = from.min(to)..=from.max(to);
        self.selected = self.shown[range].iter().map(|it| it.path.clone()).collect();
        self.cursor = place;
    }

    /// With the arrow keys and such. `grid` says how many files are next to and above each other.
    pub fn move_cursor(&mut self, ui: &Ui, (columns, rows): (usize, usize), typing: bool) {
        let count = self.shown.len();
        let now = self.index_of(&self.cursor);
        let now = now.filter(|_| !self.selected.is_empty());
        let step = |key| match key {
            Key::ArrowDown => Some(columns as isize),
            Key::ArrowUp => Some(-(columns as isize)),
            Key::PageDown => Some((columns * rows) as isize),
            Key::PageUp => Some(-((columns * rows) as isize)),
            _ if typing => None,
            Key::ArrowRight if columns > 1 => Some(1),
            Key::ArrowLeft if columns > 1 => Some(-1),
            Key::Home => Some(-(count as isize)),
            Key::End => Some(count as isize),
            _ => None,
        };
        let mut moved = None;
        ui.input_mut(|input| {
            input.events.retain(|event| {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                else {
                    return true;
                };
                let step = step(*key).filter(|_| !modifiers.alt && !modifiers.ctrl);
                let Some(step) = step else { return true };
                moved = Some((step, modifiers.shift));
                false
            });
        });
        let Some((step, extend)) = moved.filter(|_| count > 0) else {
            return;
        };
        let last = count as isize - 1;
        let next = match now {
            Some(now) => (now as isize + step).clamp(0, last) as usize,
            None if step == count as isize => last as usize,
            None => 0,
        };
        let path = self.shown[next].path.clone();
        match extend {
            true => self.select_to(&path),
            false => self.select_only(&path),
        }
        self.reveal = true;
    }
}
