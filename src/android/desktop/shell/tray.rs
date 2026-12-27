//! The icons of programs in the bar, left of the status.

use egui::{Image, Popup, PopupCloseBehavior, Rect, Response, SetOpenCommand, Ui, Vec2};

use super::{
    bar::{self, items, Bar},
    icons, theme, widgets, Shell,
};
use crate::android::desktop::{
    dbus::{
        tray::{Item, Look, SIZE},
        Bus,
    },
    menus::Command,
    server::Screen,
    windows::NARROW,
};

const WIDTH: f32 = 36.0;

impl Shell {
    pub(super) fn tray(&mut self, ui: &mut Ui, screen: &Screen) {
        let bus = &self.notices.bus;
        let items = bus.tray.items();
        let icons: Vec<_> = items
            .iter()
            .filter_map(|it| Some((&**it, it.look()?)))
            .collect();
        if icons.len() > 1 && screen.size().x < NARROW {
            together(ui, &mut self.bar, bus, &icons);
            return;
        }
        // From right to left, and new ones appear on the left.
        for (item, look) in &icons {
            let response = bar::button(ui, item.id(), WIDTH);
            let rect = Rect::from_center_size(response.rect.center(), Vec2::splat(SIZE));
            match &look.picture {
                Some(picture) => {
                    Image::new(picture)
                        .maintain_aspect_ratio(true)
                        .fit_to_exact_size(rect.size())
                        .paint_at(ui, rect);
                }
                None => icons::paint(ui, "disk", rect.center(), 18.0, theme::LIGHT),
            }
            let id = Popup::default_response_id(&response);
            if response.clicked() && !look.is_menu && !Popup::is_id_open(ui.ctx(), id) {
                bus.tray.activate(item, id);
            }
            let opens = response.secondary_clicked() || (look.is_menu && response.clicked());
            show(&mut self.bar, bus, look, &response, opens);
            response.on_hover_text(&look.title);
        }
    }
}

/// The menu of one.
fn show(bar: &mut Bar, bus: &Bus, look: &Look, response: &Response, opens: bool) {
    let Some(source) = &look.menu else {
        return;
    };
    let id = Popup::default_response_id(response);
    let popup = Popup::menu(response)
        .open_memory(opens.then_some(SetOpenCommand::Toggle))
        .gap(2.0);
    let mut chosen = Vec::new();
    let waits = || bus.is_awaited(source);
    bar.show(popup, id, waits, |ui, opens| {
        for menu in bus.menus(source) {
            items(ui, opens, &menu, Some(source), bus, &mut chosen);
        }
    });
    choose(bus, look, chosen);
}

fn choose(bus: &Bus, look: &Look, chosen: Vec<Command>) {
    let commands = chosen.into_iter().filter_map(|it| it.remote);
    for (source, command) in look.menu.iter().zip(commands) {
        bus.choose(source, &command);
    }
}

/// On a phone there is only room for one symbol.
fn together(ui: &mut Ui, bar: &mut Bar, bus: &Bus, icons: &[(&Item, Look)]) {
    let response = bar::button(ui, "tray", WIDTH);
    icons::paint(ui, "up", response.rect.center(), 18.0, theme::LIGHT);
    let id = Popup::default_response_id(&response);
    let popup = Popup::menu(&response)
        .close_behavior(PopupCloseBehavior::CloseOnClick)
        .gap(2.0);
    let sources = || icons.iter().filter_map(|it| it.1.menu.as_ref());
    let waits = || sources().any(|it| bus.is_awaited(it));
    bar.show(popup, id, waits, |ui, _| {
        for (item, look) in icons {
            let menus = look.menu.as_ref().map(|it| bus.menus(it));
            widgets::submenu(ui, None, &look.title, |ui| {
                if !look.is_menu && widgets::menu_item(ui, "Open") {
                    bus.tray.activate(item, id);
                }
                widgets::menu_gap(ui);
                let mut chosen = Vec::new();
                for menu in menus.iter().flatten() {
                    let opens = ui.is_sizing_pass();
                    items(ui, opens, menu, look.menu.as_ref(), bus, &mut chosen);
                }
                choose(bus, look, chosen);
            });
        }
    });
}
