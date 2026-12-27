//! An open folder, and what the user does in it.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::Instant,
};

use egui::{Key, Ui};

use super::{
    folder::{sort_key, File, Folder, Listing, Search, Tools},
    linux::Linux,
    network, Sort, View,
};
use crate::android::{bridges, desktop::entries::Entries};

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
    /// The one it is in, to notice when it is there again.
    above: Option<Folder>,
    pub listing: Listing,
    /// The folder can be changed.
    pub writable: bool,
    pub gate: Option<Gate>,
    pub search: Option<String>,
    deeper: Option<Search>,
    pub typed_path: Option<String>,
    /// Sorted, and without those that shouldn't be seen.
    pub shown: Vec<File>,
    /// How many there are that the desktop has no room for.
    pub more: usize,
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
        let is_far = network::server(&start).is_some();
        let is_folder = is_volume || is_far || tools.linux.content(&start).is_dir();
        let place = start
            .parent()
            .filter(|_| !is_folder)
            .unwrap_or(&start)
            .to_owned();
        Self {
            awaited: (!is_folder).then_some(start).into_iter().collect(),
            ..Self::at(place, tools)
        }
    }

    /// In this folder, even if it isn't there.
    pub fn at(place: PathBuf, tools: &Tools) -> Self {
        Self {
            opened: Instant::now(),
            folder: Folder::open(&place, tools, true),
            above: None,
            listing: unread(&place),
            writable: tools.linux.may_change(&place),
            gate: None,
            back: Vec::new(),
            ahead: Vec::new(),
            search: None,
            deeper: None,
            typed_path: None,
            shown: Vec::new(),
            more: 0,
            stale: true,
            selected: HashSet::new(),
            cursor: None,
            anchor: None,
            awaited: Vec::new(),
            place,
            reveal: false,
            picking: false,
            renaming: None,
        }
    }

    fn gate(&self, linux: &Linux) -> Option<Gate> {
        let volumes = bridges::volumes();
        let volume = volumes.iter().find(|it| self.place.starts_with(&it.path));
        if linux.is_closed(&self.place) {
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
        if let Some(listing) = self.folder.news() {
            self.listing = listing;
            self.stale = true;
        }
        if self.listing.is_ok() || network::server(&self.place).is_some() {
            self.above = None;
        } else if self.above.is_none() {
            let above = self.place.parent();
            self.above = above.map(|it| Folder::open(it, tools, false));
        } else if self.above.as_mut().is_some_and(|it| it.news().is_some()) {
            self.refresh(tools);
        }
        self.stale |= self.deeper.as_mut().is_some_and(|it| it.update());
    }

    /// Find out what to show, and in which order. `room`: for so many on the desktop, where apps
    /// come first.
    pub fn arrange(&mut self, view: &View, entries: &Entries, room: Option<usize>) {
        if !std::mem::take(&mut self.stale) {
            return;
        }
        let words = self.search.as_deref().unwrap_or_default().to_lowercase();
        let files = self.listing.as_deref().unwrap_or_default().iter();
        let files = files.filter(|it| view.hidden_files || !it.is_dotfile());
        let files = files.filter(|it| it.name.to_lowercase().contains(&words));
        self.shown = files.cloned().collect();
        for file in self.shown.iter_mut().filter(|it| !it.is_folder) {
            file.app = entries.of_file(&file.path).cloned();
            if let Some(app) = &file.app {
                file.key = sort_key(&app.name);
            }
        }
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
            let group = |it: &File| (room.is_some() && it.app.is_some(), it.is_folder);
            group(b).cmp(&group(a)).then(order)
        });
        self.more = 0;
        if let Some(room) = room.filter(|it| self.shown.len() > *it) {
            // The last place tells how many.
            self.more = self.shown.len() + 1 - room;
            self.shown.truncate(room - 1);
        }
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
        if self.listing.is_err() {
            self.listing = unread(&self.place);
        }
        // By name alone, those that are shown would change places for a moment.
        let names_first = self.shown.is_empty() || !self.awaited.is_empty();
        self.folder = Folder::open(&self.place, tools, names_first);
        if let Some(listing) = self.folder.news() {
            self.listing = listing;
        }
        self.stale = true;
    }

    fn show_folder(&mut self, path: PathBuf, tools: &Tools) {
        self.writable = tools.linux.may_change(&path);
        self.listing = unread(&path);
        self.place = path;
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
        } else if network::server(&path).is_some() {
            // Connect again.
            self.refresh(tools);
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

    /// The folder that this one is in, unless there is nothing to see.
    pub fn above(&self, linux: &Linux) -> Option<PathBuf> {
        let above = self.place.parent()?;
        let shows = self.place != linux.trash() && above != Path::new(network::ROOT);
        shows.then(|| above.to_owned())
    }

    pub fn go_up(&mut self, tools: &Tools) {
        if let Some(above) = self.above(&tools.linux) {
            let last = self.place.clone();
            self.go(above, tools);
            self.awaited.push(last);
        }
    }

    /// Show what has these words in its name. Without any, everything is there again.
    pub fn search_for(&mut self, words: String, dotfiles: bool, tools: &Tools) {
        self.deeper = (!words.is_empty())
            .then(|| Search::start(&self.place, words.to_lowercase(), dotfiles, false, tools));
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

    /// With the arrow keys and such. `steps`: see `Browser::grid`.
    pub fn move_cursor(&mut self, ui: &Ui, steps: [usize; 3], typing: bool) {
        let [beside, below, page] = steps.map(|it| it as isize);
        let count = self.shown.len();
        let now = self.index_of(&self.cursor);
        let now = now.filter(|_| !self.selected.is_empty());
        let step = |key| match key {
            Key::ArrowDown => Some(below),
            Key::ArrowUp => Some(-below),
            Key::PageDown => Some(page),
            Key::PageUp => Some(-page),
            _ if typing => None,
            Key::ArrowRight if beside > 0 => Some(beside),
            Key::ArrowLeft if beside > 0 => Some(-beside),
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

/// What to show of a folder before there is an answer. Only servers take long enough to see it.
fn unread(place: &Path) -> Listing {
    match network::server(place) {
        Some(_) => Err("Loading"),
        None => Ok(Vec::new()),
    }
}
