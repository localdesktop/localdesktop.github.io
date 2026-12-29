//! Where the windows of apps were last, for the next one to open there, and which are open.

use std::{
    path::PathBuf,
    sync::mpsc::Sender,
    time::{Duration, Instant},
};

use egui::Rect;
use serde::{Deserialize, Serialize};

use super::{
    settings,
    windows::{Placement, Window},
};

const NAME: &str = "localdesktop-windows";
/// After windows were opened or closed. If Linux ends alone, all close before it starts again, and
/// `reopen` still has to know them.
pub const SETTLED: Duration = Duration::from_secs(3);
/// How long apps that open again may take to show a window, or to take the desktop down.
const TRIAL: Duration = Duration::from_secs(30);
/// The apps it knows at most.
const MOST: usize = 200;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub app: String,
    /// The name of its screen.
    pub screen: String,
    /// See `Window::floating`: left, top, right and bottom.
    floating: [f32; 4],
    pub placement: Placement,
    #[serde(default)]
    pub minimized: bool,
}

impl Place {
    pub fn new(window: &Window, screen: String, floating: Rect, placement: Placement) -> Self {
        let (min, max) = (floating.min, floating.max);
        Self {
            app: window.app_id.clone(),
            screen,
            floating: [min.x, min.y, max.x, max.y],
            placement,
            minimized: window.minimized,
        }
    }

    pub fn floating(&self) -> Rect {
        let [left, top, right, bottom] = self.floating;
        Rect::from_x_y_ranges(left..=right, top..=bottom)
    }
}

/// An app with a window.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Open {
    pub app: String,
    /// What Files and the Terminal show.
    pub folder: Option<PathBuf>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// The one that changed last is at the end.
    places: Vec<Place>,
    open: Vec<Open>,
    /// They were opened again less than `TRIAL` ago.
    tried: bool,
}

pub struct Places {
    saved: Saved,
    save: Sender<Saved>,
    /// What was opened again and has no window yet, and when that was.
    awaited: Vec<Open>,
    reopened: Instant,
    /// The next start is with an empty desktop.
    pub quits: bool,
}

impl Places {
    pub fn load() -> Self {
        Self {
            saved: settings::load(NAME),
            save: settings::saver(NAME),
            awaited: Vec::new(),
            reopened: Instant::now(),
            quits: false,
        }
    }

    pub fn of(&self, app: &str) -> Option<&Place> {
        self.saved.places.iter().find(|it| it.app == app)
    }

    pub fn keep(&mut self, place: Place) {
        let places = &mut self.saved.places;
        if places.contains(&place) {
            return;
        }
        places.retain(|it| it.app != place.app);
        places.push(place);
        places.drain(..places.len().saturating_sub(MOST));
        let _ = self.save.send(self.saved.clone());
    }

    /// Returns when to call it again. `leaves`: if the desktop ends now, it isn't because of them.
    pub fn keep_open(&mut self, mut open: Vec<Open>, leaves: bool) -> Option<Instant> {
        let is_trial = self.reopened.elapsed() < TRIAL;
        if is_trial {
            self.awaited = missing(&self.awaited, &open);
            open.extend_from_slice(&self.awaited);
        }
        if self.quits {
            open.clear();
        }
        self.saved.open = open;
        self.saved.tried &= is_trial && !leaves;
        let _ = self.save.send(self.saved.clone());
        self.saved.tried.then(|| self.reopened + TRIAL)
    }

    /// What was open before Linux ended, and isn't now. Nothing if it ended soon after they were
    /// opened again: one of them could be why.
    pub fn reopen(&mut self, open: &[Open]) -> Vec<Open> {
        self.awaited = match self.saved.tried {
            true => Vec::new(),
            false => missing(&self.saved.open, open),
        };
        self.reopened = Instant::now();
        self.saved.tried |= !self.awaited.is_empty();
        self.awaited.clone()
    }

    /// Whether some of that still has no window.
    pub fn is_reopening(&self) -> bool {
        !self.awaited.is_empty() && self.reopened.elapsed() < TRIAL
    }
}

fn missing(before: &[Open], open: &[Open]) -> Vec<Open> {
    let is_gone = |it: &&Open| !open.iter().any(|other| other.app == it.app);
    before.iter().filter(is_gone).cloned().collect()
}
