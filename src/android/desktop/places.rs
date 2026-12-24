//! Where the windows of apps were last, for the next one to open there.

use std::{
    sync::mpsc::{self, Sender},
    thread,
};

use egui::Rect;
use serde::{Deserialize, Serialize};

use super::{settings, windows::Placement};

const NAME: &str = "localdesktop-windows";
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
}

impl Place {
    pub fn new(app: String, screen: String, floating: Rect, placement: Placement) -> Self {
        let (min, max) = (floating.min, floating.max);
        Self {
            app,
            screen,
            floating: [min.x, min.y, max.x, max.y],
            placement,
        }
    }

    pub fn floating(&self) -> Rect {
        let [left, top, right, bottom] = self.floating;
        Rect::from_x_y_ranges(left..=right, top..=bottom)
    }
}

pub struct Places {
    /// The one that changed last is at the end.
    all: Vec<Place>,
    save: Sender<Vec<Place>>,
}

impl Places {
    pub fn load() -> Self {
        let (save, changed) = mpsc::channel::<Vec<Place>>();
        thread::spawn(move || {
            while let Ok(all) = changed.recv() {
                settings::save(NAME, &changed.try_iter().last().unwrap_or(all));
            }
        });
        Self {
            all: settings::load(NAME),
            save,
        }
    }

    pub fn of(&self, app: &str) -> Option<&Place> {
        self.all.iter().find(|it| it.app == app)
    }

    pub fn keep(&mut self, place: Place) {
        if self.all.contains(&place) {
            return;
        }
        self.all.retain(|it| it.app != place.app);
        self.all.push(place);
        self.all.drain(..self.all.len().saturating_sub(MOST));
        let _ = self.save.send(self.all.clone());
    }
}
