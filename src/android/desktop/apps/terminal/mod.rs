//! A terminal with a shell of the user.

mod boxes;
mod colors;
mod keys;
mod paint;
mod pty;
mod search;
mod split;
mod view;

use std::{os::fd::RawFd, path::PathBuf, time::Duration};

use egui::{
    pos2, vec2, Align2, Area, Color32, Context, Event, EventFilter, IMEPurpose, Id, Key, Modifiers,
    Order, Popup, Pos2, Rect, Response, Sense, SetOpenCommand, Ui, Vec2,
};

use self::{
    paint::Cells,
    pty::End,
    split::Split,
    view::{View, Wish},
};
use super::{files, App, OurApp};
use crate::android::desktop::{
    menus::{self, menu, Menu},
    session::quote,
    shell::{
        icons,
        layout::Chrome,
        pan::EXTRA_KEYS_HEIGHT,
        theme,
        widgets::{self, TabWish, TABS},
        Action, Shared,
    },
};

const FONT_SIZE: f32 = 14.0;
/// A terminal needs this much to give half of it away.
const ROOM: f32 = 240.0;
/// None of them moves the focus.
const ALL_KEYS: EventFilter = EventFilter {
    tab: true,
    horizontal_arrows: true,
    vertical_arrows: true,
    escape: true,
};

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
    tabs: Vec<Split>,
    active: usize,
    font_size: f32,
    /// Ctrl and Alt of the extra keys, for the next key.
    sticky: Modifiers,
    /// Where the menu is, and the link there.
    menu: (Pos2, Option<String>),
    /// Close these, if the user says yes to this question.
    question: Option<(Vec<RawFd>, String)>,
    done: bool,
}

impl Terminal {
    pub fn new(command: Option<String>) -> Self {
        Self {
            command,
            tabs: Vec::new(),
            active: 0,
            font_size: FONT_SIZE,
            sticky: Modifiers::NONE,
            menu: (Pos2::ZERO, None),
            question: None,
            done: false,
        }
    }

    /// Start a terminal in the folder of the active one.
    fn start(&mut self, ui: &Ui) -> Option<View> {
        let last = self.tabs.get_mut(self.active).map(Split::active);
        let last = last.map(|it| &*it);
        let rect = last.map_or(ui.max_rect(), |it| it.rect);
        let cells = Cells::new(ui.ctx(), self.font_size);
        match View::start(ui, rect, cells, self.command.as_deref(), last) {
            Ok(view) => {
                self.command = None;
                Some(view)
            }
            Err(error) => {
                log::error!("Failed to open a terminal: {error}");
                None
            }
        }
    }

    /// In a new tab.
    fn open(&mut self, ui: &Ui) {
        if let Some(view) = self.start(ui) {
            self.tabs.push(Split::new(view));
            self.active = self.tabs.len() - 1;
        }
    }

    /// In the same tab, if there is room.
    fn split(&mut self, ui: &Ui, below: bool) {
        let size = self.tabs[self.active].active().rect.size();
        if (if below { size.y } else { size.x }) < ROOM {
            return;
        }
        if let Some(view) = self.start(ui) {
            self.tabs[self.active].add(view, below);
        }
    }

    fn views(&self) -> impl Iterator<Item = &View> {
        self.tabs.iter().flat_map(Split::views)
    }

    /// The one that was used last.
    fn view(&self) -> Option<&View> {
        let views = self.tabs.get(self.active)?.views().into_iter();
        views.max_by(|a, b| a.used.total_cmp(&b.used))
    }

    /// Close these terminals. If programs run in them, ask first.
    fn close(&mut self, ids: Vec<RawFd>) {
        let views = self.views().filter(|it| ids.contains(&it.id()));
        let programs: Vec<_> = views.filter_map(|it| it.pty.program()).collect();
        let what = match &programs[..] {
            [] => return self.remove(&ids),
            [program] => program.clone(),
            all => format!("{} programs", all.len()),
        };
        self.question = Some((ids, format!("Close and stop {what}?")));
    }

    /// The window closes with the last one, and shows them until it is gone.
    fn remove(&mut self, ids: &[RawFd]) {
        let stays = |view: &View| !ids.contains(&view.id());
        if !self.views().any(stays) {
            self.done = true;
            return;
        }
        let stay: Vec<_> = self.tabs.iter_mut().map(|it| it.retain(&stays)).collect();
        let before = stay[..self.active].iter().filter(|it| **it).count();
        let mut stay = stay.into_iter();
        self.tabs.retain(|_| stay.next() == Some(true));
        self.active = before.min(self.tabs.len() - 1);
    }
}

impl App for Terminal {
    fn ui(&mut self, ui: &mut Ui, shared: &mut Shared, chrome: Chrome) {
        let mut rect = ui.max_rect();
        let ended = self.views().filter(|it| it.end() == Some(End::Done));
        let ended: Vec<_> = ended.map(View::id).collect();
        if !ended.is_empty() {
            self.remove(&ended);
        }

        let id = ui.scope_id().with("terminal");
        let focused = chrome.focused && self.question.is_none();
        let has_focus = focused && self.take_focus(ui, id);
        // Android's keyboard is only over ours if there is one screen.
        if focused && shared.screens.len() == 1 {
            self.extra_keys(ui.ctx());
        }
        if self.tabs.is_empty() {
            self.open(ui);
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            let text = "Linux can't start a terminal right now";
            let (align, font) = (Align2::CENTER_CENTER, theme::font());
            widgets::text(ui, rect, align, text, font, theme::LIGHT);
            // Try again.
            return ui.ctx().request_repaint_after(Duration::from_secs(1));
        };
        let field = id.with(tab.active().id());
        let searches = focused && ui.memory(|it| it.has_focus(field));
        if (has_focus || searches) && !Popup::is_any_open(ui.ctx()) {
            self.keys(ui, shared, searches);
        }
        if self.tabs.len() > 1 {
            let strip = rect.with_max_y(rect.top() + TABS);
            rect.min.y = strip.bottom();
            self.tabs(ui, strip);
        }

        let response = ui.interact(rect, id, Sense::click_and_drag());
        let cells = Cells::new(ui.ctx(), self.font_size);
        let tab = &mut self.tabs[self.active];
        let free = tab.arrange(ui, rect, self.question.is_none());
        let active = tab.active().id();
        let mut wish = None;
        for view in tab.views_mut() {
            let is_active = view.id() == active;
            wish = wish.or(view.ui(ui, cells.clone(), has_focus && is_active, free));
            if !is_active {
                let shade = theme::NIGHT.gamma_multiply(0.35);
                ui.painter().rect_filled(view.rect.shrink(6.0), 0.0, shade);
            }
        }
        for view in tab.views_mut() {
            let gets_keys = view.id() == active && self.question.is_none();
            view.search_bar(ui, id.with(view.id()), gets_keys);
        }
        let view = tab.active();
        if view.id() != active {
            ui.ctx().request_repaint();
        }
        if has_focus {
            let rect = view.rect;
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

        if let Some((ids, text)) = self.question.take() {
            let mut dialog = chrome.dialog(ui, files::QUESTION.into());
            match files::confirm(&mut dialog, &text, "Close", chrome.focused) {
                Some(true) => self.remove(&ids),
                Some(false) => {}
                None => self.question = Some((ids, text)),
            }
        }
    }

    fn title(&self) -> String {
        self.view().map_or("Terminal".into(), View::title)
    }

    fn folder(&self) -> Option<PathBuf> {
        self.view()?.pty.folder()
    }

    fn color(&self) -> Option<Color32> {
        Some(theme::NIGHT)
    }

    fn menus(&self, _shared: &Shared) -> Vec<Menu> {
        let close = if self.is_split() {
            "Close split"
        } else {
            "Close tab"
        };
        let tabs = [
            ("New tab", "Ctrl+Shift+T"),
            ("Split right", "Ctrl+Shift+D"),
            ("Split down", "Ctrl+Shift+E"),
            ("", ""),
            ("Next tab", "Ctrl+Tab"),
            (close, "Ctrl+Shift+W"),
        ];
        vec![menu("Tab", &tabs), menus::edit_in_terminal(), menus::zoom()]
    }

    fn is_done(&self) -> bool {
        self.done || !self.tabs.is_empty() && self.views().all(|it| it.end() == Some(End::Done))
    }

    fn may_close(&mut self) -> bool {
        if !self.is_done() {
            self.close(self.views().map(View::id).collect());
        }
        self.is_done()
    }
}

fn open_link(shared: &mut Shared, link: &str) {
    let command = format!("xdg-open {}", quote(link));
    shared.actions.push(Action::Run(command));
}

impl Terminal {
    fn is_split(&self) -> bool {
        let tab = self.tabs.get(self.active);
        tab.is_some_and(|it| it.views().len() > 1)
    }

    /// Returns whether the keys are for the terminal, and not for a menu or such.
    fn take_focus(&self, ui: &Ui, id: Id) -> bool {
        ui.ctx().memory_mut(|memory| {
            if memory.focused().is_none() {
                memory.request_focus(id);
            }
            memory.set_focus_lock_filter(id, ALL_KEYS);
            memory.has_focus(id)
        })
    }

    /// `searches`: a text field gets all but the shortcuts.
    fn keys(&mut self, ui: &Ui, shared: &mut Shared, searches: bool) {
        for event in ui.input(|it| it.events.clone()) {
            if let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            {
                if self.shortcut(ui, shared, key, modifiers) {
                    continue;
                }
            }
            if searches {
                continue;
            }
            let tab = &mut self.tabs[self.active];
            let view = tab.active();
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
                    let mut views = tab.views_mut().into_iter();
                    let view = views.find(|it| it.is_at(ui, pos) && !it.wants_mouse(held));
                    if let Some(view) = view {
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
                        let ids = [view.id()];
                        return self.remove(&ids);
                    }
                    view.key(key, modifiers, &mut self.sticky);
                }
                _ => {}
            }
        }
    }

    /// Returns whether this is one of ours, and not for the shell.
    fn shortcut(&mut self, ui: &Ui, shared: &mut Shared, key: Key, held: Modifiers) -> bool {
        let count = self.tabs.len();
        let is_split = self.is_split();
        let tab = &mut self.tabs[self.active];
        match (key, held.ctrl && !held.alt, held.shift) {
            (Key::C, true, true) => {
                if let Some(text) = tab.active().selected() {
                    ui.ctx().copy_text(text);
                }
            }
            // `Desktop::type_key` pastes.
            (Key::V, true, true) | (Key::Insert, false, true) => {}
            (Key::F, true, true) => tab.active().search.get_or_insert_default().fresh = true,
            (Key::T, true, true) => self.open(ui),
            (Key::D, true, true) => self.split(ui, false),
            (Key::E, true, true) => self.split(ui, true),
            (Key::W, true, true) => {
                let ids = vec![tab.active().id()];
                self.close(ids);
            }
            (Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown, true, true)
                if is_split =>
            {
                let way = match key {
                    Key::ArrowLeft => Vec2::LEFT,
                    Key::ArrowRight => Vec2::RIGHT,
                    Key::ArrowUp => Vec2::UP,
                    _ => Vec2::DOWN,
                };
                if let Some(view) = tab.next_to_active(way) {
                    view.used = ui.input(|it| it.time);
                }
            }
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

    fn show_menu(&mut self, shared: &mut Shared, response: &Response, opens: bool) {
        let (at, link) = self.menu.clone();
        let popup = Popup::menu(response).at_position(at);
        let popup = popup.open_memory(opens.then_some(SetOpenCommand::Bool(true)));
        popup.show(|ui| {
            ui.set_min_width(220.0);
            if let Some(link) = &link {
                if widgets::menu_line(ui, None, "Open link", "Ctrl+click") {
                    open_link(shared, link);
                }
                if widgets::menu_item(ui, "Copy link") {
                    ui.ctx().copy_text(link.clone());
                }
                widgets::menu_gap(ui);
            }
            let is_split = self.is_split();
            let view = self.tabs[self.active].active();
            let mut item = |ui: &mut Ui, text, keys: &str| {
                if widgets::menu_line(ui, None, text, keys) {
                    shared.actions.push(Action::Press(keys.into()));
                }
            };
            let selected = view.selected().is_some();
            ui.add_enabled_ui(selected, |ui| item(ui, "Copy", "Ctrl+Shift+C"));
            item(ui, "Paste", "Ctrl+Shift+V");
            item(ui, "Find", "Ctrl+Shift+F");
            if widgets::menu_item(ui, "Clear") {
                view.clear();
            }
            widgets::menu_gap(ui);
            item(ui, "Split right", "Ctrl+Shift+D");
            item(ui, "Split down", "Ctrl+Shift+E");
            if is_split {
                item(ui, "Close split", "Ctrl+Shift+W");
            }
            item(ui, "New tab", "Ctrl+Shift+T");
            item(ui, "New window", "Ctrl+Shift+N");
            widgets::menu_gap(ui);
            if widgets::menu_item(ui, "Open in Files") {
                let open = view.pty.folder();
                let open = open.map(|it| Action::Open(OurApp::Files(Some(it))));
                shared.actions.extend(open);
            }
        });
    }

    fn tabs(&mut self, ui: &mut Ui, strip: Rect) {
        let titles: Vec<_> = self.tabs.iter_mut().map(|it| it.active().title()).collect();
        match widgets::tabs(ui, strip, &titles, self.active, theme::LIGHT, |_, _, _| {}) {
            Some(TabWish::Show(index)) => self.active = index,
            Some(TabWish::Close(index)) => self.close(self.tabs[index].ids()),
            Some(TabWish::New) => self.open(ui),
            None => {}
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
                    if let Some(view) = self.tabs.get_mut(self.active).map(Split::active) {
                        view.key(key, Modifiers::NONE, &mut self.sticky);
                    }
                }
                Extra::Text => {
                    if let Some(view) = self.tabs.get_mut(self.active).map(Split::active) {
                        view.send(name.as_bytes());
                    }
                }
            }
        }
    }
}
