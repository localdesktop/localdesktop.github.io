//! The symbols in the bar for the microphone and the cameras that Linux programs use right now.

use std::{
    collections::BTreeSet,
    sync::{Mutex, PoisonError},
};

use egui::{Popup, Ui};

use super::{bar, icons, theme};
use crate::android::app::event_loop::{send_event, AppUserEvent};

static IN_USE: Mutex<BTreeSet<&str>> = Mutex::new(BTreeSet::new());

/// `name` is what the user reads.
pub fn set(name: &'static str, on: bool) {
    let mut all = IN_USE.lock().unwrap_or_else(PoisonError::into_inner);
    let changed = if on {
        all.insert(name)
    } else {
        all.remove(name)
    };
    if changed {
        send_event(AppUserEvent::WirelessRedraw);
    }
}

/// Someone may only listen or watch for a long time.
pub fn any() -> bool {
    let all = IN_USE.lock().unwrap_or_else(PoisonError::into_inner);
    !all.is_empty()
}

pub(super) fn symbols(ui: &mut Ui) {
    let all = IN_USE.lock().unwrap_or_else(PoisonError::into_inner);
    for name in all.iter() {
        let response = bar::button(ui, name, 36.0);
        let symbol = match *name {
            "Microphone" => "microphone",
            _ => "video",
        };
        icons::paint(ui, symbol, response.rect.center(), 18.0, theme::LIGHT);
        Popup::menu(&response).gap(2.0).show(|ui| ui.label(*name));
        response.on_hover_text(*name);
    }
}
