//! A terminal with a shell of the user.

mod boxes;
mod colors;
mod keys;
mod paint;
mod pty;
mod view;

use std::time::Duration;

use egui::{
    pos2, vec2, Align2, Area, Color32, Context, Event, EventFilter, IMEPurpose, Id, Key, Modifiers,
    Order, Popup, Pos2, Rect, Response, Sense, SetOpenCommand, Ui,
};

use self::{
    paint::Cells,
    pty::End,
    view::{View, Wish},
};
use super::{App, OurApp};
use crate::android::desktop::{
    menus::{self, menu, Menu},
    session::quote,
    shell::{icons, layout::Chrome, pan::EXTRA_KEYS_HEIGHT, theme, widgets, Action, Shared},
};

const FONT_SIZE: f32 = 14.0;
const TAB_STRIP: f32 = 36.0;

/// What a touch keyboard lacks: what is on it, and what it types.
const EXTRA_KEYS: [(&str, Extra); 12] = [
    ("Esc", Extra::Key(Key::Escape)),
    ("Tab", Extra::Key(Key::Tab)),
    ("Ctrl", Extra::Ctrl),
    ("Alt", Extra::Alt),
    ("back", Extra::Key(Key::ArrowLeft)),
    ("down", Extra::Key(Key::ArrowDown)),
    ("chevron up", Extra::Key(Key::ArrowUp)),
    ("forward", Extra::Key(Key::ArrowRight)),
    ("/", Extra::Text),
    ("-", Extra::Text),
    ("|", Extra::Text),
    ("~", Extra::Text),
];

#[derive(Clone, Copy, PartialEq)]
enum Extra {
    Key(Key),
    Ctrl,
    Alt,
    Text,
}

pub struct Terminal {
    /// To run instead of a shell.
    command: Option<String>,
    views: Vec<View>,
    active: usize,
    font_size: f32,
    /// Ctrl and Alt of the extra keys, for the next key.
    sticky: Modifiers,
    /// Where the menu is, and the link there.
    menu: (Pos2, Option<String>),
    done: bool,
}

impl Terminal {
    pub fn new(command: Option<String>) -> Self {
        Self {
            command,
            views: Vec::new(),
            active: 0,
            font_size: FONT_SIZE,
            sticky: Modifiers::NONE,
            menu: (Pos2::ZERO, None),
            done: false,
        }
    }

    fn open(&mut self, ui: &Ui, rect: Rect) {
        let cells = Cells::new(ui.ctx(), self.font_size);
        match View::start(ui, rect, cells, self.command.as_deref()) {
            Ok(view) => {
                self.command = None;
                self.views.push(view);
                self.active = self.views.len() - 1;
            }
            Err(error) => log::error!("Failed to open a terminal: {error}"),
        }
    }

    /// Close a tab, or the window with the last one.
    fn close(&mut self, index: usize) {
        if self.views.len() == 1 {
            self.done = true;
            return;
        }
        self.views.remove(index);
        if self.active > index || self.active == self.views.len() {
            self.active = self.active.saturating_sub(1);
        }
    }
}

impl App for Terminal {
    fn ui(&mut self, ui: &mut Ui, shared: &mut Shared, Chrome { focused, .. }: Chrome) {
        let mut rect = ui.max_rect();
        for index in (0..self.views.len()).rev() {
            if self.views[index].end() == Some(End::Done) {
                self.close(index);
            }
        }

        let id = ui.scope_id().with("terminal");
        let has_focus = focused && self.take_focus(ui, id);
        if focused {
            self.extra_keys(ui.ctx());
        }
        if self.views.is_empty() {
            self.open(ui, rect);
        }
        if self.views.is_empty() {
            let text = "Linux can't start a terminal right now";
            let (align, font) = (Align2::CENTER_CENTER, theme::font());
            widgets::text(ui, rect, align, text, font, theme::LIGHT);
            // Try again.
            return ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        if has_focus && !Popup::is_any_open(ui.ctx()) {
            self.keys(ui, shared, rect);
        }
        if self.views.len() > 1 {
            let strip = rect.with_max_y(rect.top() + TAB_STRIP);
            rect.min.y = strip.bottom();
            self.tabs(ui, strip);
        }

        let response = ui.interact(rect, id, Sense::click_and_drag());
        let cells = Cells::new(ui.ctx(), self.font_size);
        let Some(view) = self.views.get_mut(self.active) else {
            return;
        };
        let wish = view.ui(ui, rect, cells, has_focus);
        if has_focus {
            let cursor_rect = view.cursor_rect();
            ui.ctx().output_mut(|it| {
                it.ime = Some(egui::output::IMEOutput {
                    purpose: IMEPurpose::Terminal,
                    rect,
                    cursor_rect,
                    should_interrupt_composition: false,
                });
            });
        }
        let mut opens = false;
        match wish {
            Some(Wish::Open(link)) => open_link(shared, &link),
            Some(Wish::Menu(at)) => {
                self.menu = (at, view.link(at).map(|(_, link)| link));
                opens = true;
            }
            None => {}
        }
        self.show_menu(shared, &response, opens);
    }

    fn title(&self) -> String {
        let view = self.views.get(self.active);
        view.map_or("Terminal".into(), View::title)
    }

    fn color(&self) -> Option<Color32> {
        Some(theme::NIGHT)
    }

    fn menus(&self, _shared: &Shared) -> Vec<Menu> {
        let tabs = [
            ("New tab", "Ctrl+Shift+T"),
            ("Next tab", "Ctrl+Tab"),
            ("Close tab", "Ctrl+Shift+W"),
        ];
        vec![menu("Tab", &tabs), menus::edit_in_terminal(), menus::zoom()]
    }

    fn is_done(&self) -> bool {
        self.done
            || !self.views.is_empty() && self.views.iter().all(|it| it.end() == Some(End::Done))
    }
}

fn open_link(shared: &mut Shared, link: &str) {
    let command = format!("xdg-open {}", quote(link));
    shared.actions.push(Action::Run(command));
}

impl Terminal {
    /// Returns whether the keys are for the terminal, and not for a menu or such.
    fn take_focus(&self, ui: &Ui, id: Id) -> bool {
        ui.ctx().memory_mut(|memory| {
            if memory.focused().is_none() {
                memory.request_focus(id);
            }
            let filter = EventFilter {
                tab: true,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
            };
            memory.set_focus_lock_filter(id, filter);
            memory.has_focus(id)
        })
    }

    fn keys(&mut self, ui: &Ui, shared: &mut Shared, rect: Rect) {
        for event in ui.input(|it| it.events.clone()) {
            let view = &mut self.views[self.active];
            match event {
                Event::Text(text) | Event::Ime(egui::ImeEvent::Commit(text)) => {
                    let held = std::mem::take(&mut self.sticky);
                    match text.chars().next() {
                        Some(first) if held.any() => view.send(&keys::character(first, held)),
                        _ => view.send(text.replace('\n', "\r").as_bytes()),
                    }
                }
                Event::Paste(text) => view.paste(&text),
                Event::MiddleClickPaste { pos, text } => {
                    let held = ui.input(|it| it.modifiers);
                    let is_here = ui.ctx().layer_id_at(pos) == Some(ui.layer_id());
                    if is_here && view.rect.contains(pos) && !view.wants_mouse(held) {
                        view.paste(&text);
                    }
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if view.end().is_some() && key == Key::Enter {
                        return self.close(self.active);
                    }
                    if !self.shortcut(ui, shared, rect, key, modifiers) {
                        self.views[self.active].key(key, modifiers, &mut self.sticky);
                    }
                }
                _ => {}
            }
        }
    }

    /// Returns whether this is one of ours, and not for the shell.
    fn shortcut(
        &mut self,
        ui: &Ui,
        shared: &mut Shared,
        rect: Rect,
        key: Key,
        held: Modifiers,
    ) -> bool {
        let count = self.views.len();
        match (key, held.ctrl && !held.alt, held.shift) {
            (Key::C, true, true) => self.copy(ui),
            // `Desktop::type_key` pastes.
            (Key::V, true, true) | (Key::Insert, false, true) => {}
            (Key::T, true, true) => self.open(ui, rect),
            (Key::W, true, true) => self.close(self.active),
            (Key::N, true, true) => shared.actions.push(Action::Open(OurApp::Terminal(None))),
            (Key::Tab, true, false) if count > 1 => self.active = (self.active + 1) % count,
            (Key::Tab, true, true) if count > 1 => self.active = (self.active + count - 1) % count,
            (Key::Plus | Key::Equals, true, _) => {
                self.font_size = (self.font_size + 1.0).min(40.0);
            }
            (Key::Minus, true, false) => self.font_size = (self.font_size - 1.0).max(7.0),
            (Key::Num0, true, false) => self.font_size = FONT_SIZE,
            _ => return false,
        }
        true
    }

    fn copy(&self, ui: &Ui) {
        if let Some(text) = self.views[self.active].selected() {
            ui.ctx().copy_text(text);
        }
    }

    fn show_menu(&mut self, shared: &mut Shared, response: &Response, opens: bool) {
        let (at, link) = self.menu.clone();
        let popup = Popup::menu(response).at_position(at);
        let popup = popup.open_memory(opens.then_some(SetOpenCommand::Bool(true)));
        popup.show(|ui| {
            ui.set_min_width(220.0);
            let item = |ui: &mut Ui, text, keys| widgets::menu_line(ui, None, text, keys);
            if let Some(link) = &link {
                if item(ui, "Open link", "Ctrl+click") {
                    open_link(shared, link);
                }
                if item(ui, "Copy link", "") {
                    ui.ctx().copy_text(link.clone());
                }
                widgets::menu_gap(ui);
            }
            let selected = self.views[self.active].selected().is_some();
            let copy = |ui: &mut Ui| item(ui, "Copy", "Ctrl+Shift+C");
            if ui.add_enabled_ui(selected, copy).inner {
                self.copy(ui);
            }
            if item(ui, "Paste", "Ctrl+Shift+V") {
                shared.actions.push(Action::Press("Ctrl+Shift+V".into()));
            }
            if item(ui, "Clear", "") {
                self.views[self.active].clear();
            }
            widgets::menu_gap(ui);
            if item(ui, "New tab", "Ctrl+Shift+T") {
                let rect = self.views[self.active].rect;
                self.open(ui, rect);
            }
            if item(ui, "New window", "Ctrl+Shift+N") {
                shared.actions.push(Action::Open(OurApp::Terminal(None)));
            }
        });
    }

    fn tabs(&mut self, ui: &mut Ui, strip: Rect) {
        let strip = strip.shrink2(vec2(6.0, 0.0));
        let plus = strip.with_min_x(strip.right() - TAB_STRIP);
        let width = (plus.left() - strip.left()) / self.views.len() as f32;
        let mut closed = None;
        for index in 0..self.views.len() {
            let left = strip.left() + index as f32 * width;
            let tab = Rect::from_min_size(pos2(left, strip.top()), vec2(width, TAB_STRIP));
            let id = ui.scope_id().with(("tab", index));
            let response = ui.interact(tab, id, Sense::click());
            let active = index == self.active;
            let ground = tab.shrink2(vec2(2.0, 3.0));
            widgets::ground(ui, &response, ground, theme::LIGHT, active);
            let color = theme::LIGHT.gamma_multiply(if active { 0.9 } else { 0.55 });
            let cross = tab.with_max_x(tab.left() + TAB_STRIP.min(width));
            // On a narrow one it would leave no place to choose the tab.
            let has_cross = active || width > 3.0 * TAB_STRIP;
            let margin = if has_cross { TAB_STRIP } else { 8.0 };
            let room = tab.shrink2(vec2(margin, 0.0));
            let (align, title) = (Align2::CENTER_CENTER, self.views[index].title());
            widgets::text(ui, room, align, title, theme::small_font(), color);
            if has_cross {
                let close = ui.interact(cross, id.with("close"), Sense::click());
                icons::paint(ui, "close", cross.center(), 12.0, color);
                if close.clicked() {
                    closed = Some(index);
                }
            }
            if response.clicked() {
                self.active = index;
            }
            if response.middle_clicked() {
                closed = Some(index);
            }
        }
        let new = ui.interact(plus, ui.scope_id().with("new tab"), Sense::click());
        widgets::ground(ui, &new, plus.shrink(3.0), theme::LIGHT, false);
        icons::paint(ui, "plus", plus.center(), 15.0, theme::LIGHT);
        if let Some(index) = closed {
            self.close(index);
        } else if new.clicked() {
            self.open(ui, self.views[self.active].rect);
        }
    }

    /// On top of Android's keyboard.
    fn extra_keys(&mut self, ctx: &Context) {
        let screen = ctx.viewport_rect();
        let top = ctx.content_rect().bottom();
        if top == screen.bottom() {
            return;
        }
        let row = screen.with_min_y(top).with_max_y(top + EXTRA_KEYS_HEIGHT);
        // Over the dock.
        Area::new(Id::unique("extra keys"))
            .order(Order::Tooltip)
            .fixed_pos(row.min)
            .constrain_to(screen)
            .constrain(false)
            .fade_in(false)
            .show(ctx, |ui| {
                ui.allocate_rect(row, Sense::click());
                ui.painter().rect_filled(row, 0.0, theme::PANEL);
                self.key_row(ui, row);
            });
    }

    fn key_row(&mut self, ui: &Ui, row: Rect) {
        let palette = theme::palette(ui.visuals());
        let row = row.shrink2(vec2(6.0, 0.0));
        let width = row.width() / EXTRA_KEYS.len() as f32;
        for (index, (name, extra)) in EXTRA_KEYS.into_iter().enumerate() {
            let left = row.left() + index as f32 * width;
            let rect = Rect::from_min_size(pos2(left, row.top()), vec2(width, row.height()));
            let response = ui.interact(rect, ui.scope_id().with(name), Sense::click());
            let on = match extra {
                Extra::Ctrl => self.sticky.ctrl,
                Extra::Alt => self.sticky.alt,
                _ => false,
            };
            let (fill, color) = match (on, response.is_pointer_button_down_on()) {
                (true, _) => (palette.chosen, palette.on_chosen),
                (_, true) => (theme::LIGHT.gamma_multiply(0.25), theme::LIGHT),
                _ => (theme::LIGHT.gamma_multiply(0.1), theme::LIGHT),
            };
            ui.painter()
                .rect_filled(rect.shrink2(vec2(2.0, 5.0)), theme::SMALL_CORNER, fill);
            match name {
                "back" | "down" | "chevron up" | "forward" => {
                    icons::paint(ui, name, rect.center(), 18.0, color);
                }
                _ => {
                    let font = theme::font();
                    let align = Align2::CENTER_CENTER;
                    ui.painter().text(rect.center(), align, name, font, color);
                }
            }
            if !response.clicked() {
                continue;
            }
            match extra {
                Extra::Ctrl => self.sticky.ctrl = !self.sticky.ctrl,
                Extra::Alt => self.sticky.alt = !self.sticky.alt,
                Extra::Key(key) => {
                    if let Some(view) = self.views.get_mut(self.active) {
                        view.key(key, Modifiers::NONE, &mut self.sticky);
                    }
                }
                Extra::Text => {
                    if let Some(view) = self.views.get_mut(self.active) {
                        view.send(name.as_bytes());
                    }
                }
            }
        }
    }
}
