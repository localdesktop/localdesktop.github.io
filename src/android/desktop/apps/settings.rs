//! What can be changed about the desktop.

mod apps;

use std::{
    fs,
    path::Path,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

use egui::{
    pos2, vec2, Align, Align2, Button, Context, Frame, Id, Image, Key, Label, Layout, Margin,
    Popup, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};

use super::{
    agents::AgentsPage,
    extensions::ExtensionsPage,
    files::{self, Linux},
    App,
};
use crate::{
    android::{
        bridges::{self, Bridge, State, DOORS},
        desktop::{
            pictures,
            server::{Screen, PHONE},
            settings::{DockPosition, OwnShortcut, Settings, ANDROID, FASTEST},
            shell::{
                icons,
                layout::Chrome,
                phone,
                shortcuts::{is_free, SHORTCUTS, WITH_MOUSE},
                theme,
                widgets::{self, icon_button, menu_line},
                Action, Shared,
            },
            system,
        },
        device_lock,
        proot::account,
        wireless_display,
    },
    core::config::{arch_fs_root, VERSION},
};

/// Of the groups on a page, which are in the middle of wider windows.
const WIDTH: f32 = 640.0;
const SEARCH: f32 = 200.0;
/// In pixels per point.
const SIZE_STEP: f32 = 0.25;
/// The screen stays at least this many points wide and high.
const SMALLEST: f32 = 320.0;

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Page {
    #[default]
    General,
    Apps,
    Displays,
    Keyboard,
    Layouts,
    NewShortcut,
    Mouse,
    Search,
    Agents,
    Phone,
    Account,
    About,
}

pub const PAGES: [(Page, &str); 10] = [
    (Page::General, "settings"),
    (Page::Apps, "grid"),
    (Page::Displays, "display"),
    (Page::Keyboard, "keyboard"),
    (Page::Mouse, "mouse"),
    (Page::Search, "search"),
    (Page::Agents, "pointer"),
    (Page::Phone, "phone"),
    (Page::Account, "user"),
    (Page::About, "info"),
];

/// Some rows that search finds: where they are, what they are, and more words.
pub const ROWS: &[(Page, &str, &str)] = &[
    (Page::General, "Accent color", "theme"),
    (Page::General, "Dock position", "taskbar left bottom right"),
    (
        Page::General,
        "Apply dock position in portrait on phone",
        "taskbar left bottom right portrait",
    ),
    (Page::General, "Hide the dock", "taskbar"),
    (
        Page::General,
        "Window buttons",
        "mac windows close minimize",
    ),
    (Page::General, "Desktop folder", "icons files wallpaper"),
    (Page::General, "Linux apps in English", "language locale"),
    (Page::General, "Size", "scale zoom larger smaller text"),
    (Page::General, "Volume", "sound loud"),
    (Page::Apps, "Install apps", "software store packages get"),
    (Page::Apps, "Remove apps", "uninstall delete"),
    (Page::Apps, "Updates", "upgrade pacman packages"),
    (Page::Keyboard, "Keyboard layouts", "language input"),
    (Page::Keyboard, "Key repeat", "delay speed"),
    (Page::Keyboard, "Shortcuts", "keys"),
    (Page::Mouse, "Pointer speed", "fast slow touchpad"),
    (
        Page::Mouse,
        "Natural scrolling",
        "direction reverse wheel touchpad",
    ),
    (
        Page::Mouse,
        "Use the screen as a trackpad",
        "touchpad cursor pointer finger touch",
    ),
    (
        Page::Agents,
        "Agents may ask to use your screen",
        "ai mcp claude codex opencode antigravity",
    ),
    (
        Page::Phone,
        "Android apps in Applications",
        "launcher search dock",
    ),
    (Page::Account, "Change name", "user login"),
    (Page::Account, "Change password", "user login sudo"),
    (Page::About, "Version", "update"),
    (Page::About, "Free space", "storage disk full"),
];

impl Page {
    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Apps => "Apps",
            Self::Displays => "Displays",
            Self::Keyboard => "Keyboard",
            Self::Layouts => "Add layout",
            Self::NewShortcut => "Add shortcut",
            Self::Mouse => "Mouse",
            Self::Search => "Search",
            Self::Agents => "Agents",
            Self::Phone => "Phone",
            Self::Account => "Account",
            Self::About => "About",
        }
    }
}

#[derive(Default)]
pub struct SettingsPage {
    page: Page,
    sidebar: bool,
    /// The name of the chosen one, and how far it is dragged to the side.
    display: (String, f32),
    /// All there are: how `Settings::layouts` calls them, and their names.
    layouts: Vec<(String, String)>,
    /// The shortcut that waits for its new keys, and those that were pressed if another has them.
    waits: Option<usize>,
    taken: Option<String>,
    search: String,
    focus_search: bool,
    /// As it is being changed.
    name: Option<String>,
    new_password: String,
    show_password: bool,
    change: Option<Receiver<Result<(), &'static str>>>,
    /// How the last change of the password went.
    changed: Option<Result<(), &'static str>>,
    extensions: ExtensionsPage,
    agents: AgentsPage,
    about: Vec<(&'static str, String)>,
    asked: Option<Receiver<Vec<(&'static str, String)>>>,
    apps: apps::Apps,
}

impl App for SettingsPage {
    fn ui(&mut self, ui: &mut Ui, shared: &mut Shared, chrome: Chrome) {
        if !chrome.focused {
            self.waits = None;
        }
        if let Some(page) = shared.settings_page.take() {
            self.open(page);
        }
        let several = shared.screens.len() > 1;
        if self.page == Page::Displays && !several {
            self.open(Page::General);
        }
        if let Some(app) = shared.removes.take() {
            self.apps.removes = Some(app);
        }
        let content = UiBuilder::new().max_rect(Chrome::content(ui));
        let scrolled = self.page(&mut ui.new_child(content), shared);
        let mut toolbar = chrome.toolbar(ui, scrolled, &mut self.sidebar);
        let title = self.page.title();
        if matches!(self.page, Page::Layouts | Page::NewShortcut) {
            if icon_button(&mut toolbar, "back", "Back").clicked() {
                self.open(Page::Keyboard);
            }
        } else if !Chrome::is_narrow(ui) {
            toolbar.add_space(8.0);
        }
        toolbar.add_space(4.0);
        let searches = matches!(self.page, Page::Apps | Page::Layouts | Page::NewShortcut);
        if !(searches && Chrome::is_narrow(ui)) {
            toolbar.heading(title);
        }
        if searches {
            toolbar.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let width = ui.available_width().min(SEARCH);
                let id = Id::unique("search settings");
                let field = widgets::search_field(ui, id, &mut self.search, width);
                if std::mem::take(&mut self.focus_search) {
                    field.request_focus();
                }
            });
        }
        if let Some(mut sidebar) = chrome.sidebar(ui, &mut self.sidebar) {
            ScrollArea::vertical().show(&mut sidebar, |ui| self.pages(ui, several));
        }
        self.apps.question(ui, shared, &chrome);
    }

    fn title(&self) -> String {
        "Settings".into()
    }

    fn size(&self) -> Vec2 {
        vec2(760.0, 560.0)
    }
}

impl SettingsPage {
    fn pages(&mut self, ui: &mut Ui, several: bool) {
        let shown = match self.page {
            Page::Layouts | Page::NewShortcut => Page::Keyboard,
            page => page,
        };
        let pages = PAGES.into_iter();
        for (page, symbol) in pages.filter(|it| several || it.0 != Page::Displays) {
            if widgets::sidebar_item(ui, symbol, page.title(), page == shown).clicked() {
                self.open(page);
            }
        }
    }

    fn open(&mut self, page: Page) {
        self.page = page;
        self.sidebar = false;
        self.name = None;
        self.new_password.clear();
        self.changed = None;
        self.search.clear();
        self.focus_search = matches!(page, Page::Layouts | Page::NewShortcut);
        self.waits = None;
        self.apps = apps::Apps::default();
        self.agents = AgentsPage::default();
    }

    /// Returns whether it is scrolled.
    fn page(&mut self, ui: &mut Ui, shared: &mut Shared) -> bool {
        let page = self.page;
        let gap = ((ui.available_width() - WIDTH) / 2.0).max(20.0);
        let column = |ui: &Ui| {
            let room = ui.available_rect_before_wrap();
            UiBuilder::new().max_rect(room.shrink2(vec2(gap, 0.0)))
        };
        if self.layouts.is_empty() {
            self.layouts = layouts();
        }
        let area = ScrollArea::vertical().id_salt(page.title());
        let shown = area.auto_shrink(false).show(ui, |ui| {
            let column = column(ui);
            ui.scope_builder(column, |ui| {
                ui.spacing_mut().item_spacing.y = 12.0;
                match page {
                    Page::General => general(ui, shared),
                    Page::Apps => self.apps.ui(ui, shared, &self.search),
                    Page::Layouts => self.new_layout(ui, shared),
                    Page::NewShortcut => self.new_shortcut(ui, shared),
                    Page::Phone => phone(ui, shared),
                    Page::Search => self.extensions.show(ui, shared),
                    Page::Agents => self.agents.show(ui, shared),
                    Page::Displays => self.displays(ui, shared),
                    Page::Account => self.account(ui, shared),
                    Page::About => self.about(ui, shared),
                    Page::Mouse => mouse(ui, shared),
                    _ => self.keyboard(ui, shared),
                }
                ui.add_space(8.0);
            });
        });
        shown.state.clamped_offset().y > 0.0
    }

    /// The screens in their order, which changes when one is dragged past another.
    fn displays(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let palette = theme::palette(ui.visuals());
        let room = vec2(ui.available_width(), 200.0);
        let (area, _) = ui.allocate_exact_size(room, Sense::hover());
        ui.painter().rect_filled(area, theme::CORNER, palette.soft);
        let mut screens: Vec<&Screen> = shared.screens.iter().collect();
        let all = screens
            .iter()
            .fold(Rect::NOTHING, |all, it| all | it.rect());
        let part = ((area.size() - Vec2::splat(40.0)) / all.size()).min_elem();
        let (chosen, moved) = &mut self.display;
        if !screens.iter().any(|it| it.name == *chosen) {
            (*chosen, *moved) = (screens[0].name.clone(), 0.0);
        }
        let center = |it: &Screen| {
            let by = match it.name == *chosen {
                true => *moved / part,
                false => 0.0,
            };
            it.rect().center().x + by
        };
        screens.sort_by(|a, b| center(a).total_cmp(&center(b)));
        let mut at = area.center() - all.size() * part / 2.0;
        let mut dropped = false;
        for screen in &screens {
            let id = Id::unique(("display", &screen.name));
            let is_chosen = screen.name == *chosen;
            let size = screen.size() * part;
            // It follows the window at once.
            let by = ui
                .ctx()
                .animate_value_with_time(id, at.x - area.left(), 0.12);
            let mut left = area.left() + by;
            if is_chosen && *moved != 0.0 {
                left = area.center().x + (screen.origin.x - all.center().x) * part + *moved;
                left = left.clamp(area.left(), area.right() - size.x);
            }
            let rect = Rect::from_min_size(pos2(left, at.y), size).shrink(3.0);
            at.x += size.x;
            let response = ui.interact(rect, id, Sense::click_and_drag());
            if response.clicked() || response.drag_started() {
                (*chosen, *moved) = (screen.name.clone(), 0.0);
            }
            if response.dragged() {
                *moved += response.drag_delta().x;
            }
            dropped |= response.drag_stopped();
            let (fill, text) = match is_chosen {
                true => (palette.chosen, palette.on_chosen),
                false => (palette.paper, palette.text),
            };
            let line = ui.visuals().window_stroke;
            ui.painter()
                .rect(rect, theme::SMALL_CORNER, fill, line, StrokeKind::Inside);
            let (align, room) = (Align2::CENTER_CENTER, rect.shrink(6.0));
            widgets::text(ui, room, align, &screen.name, theme::font(), text);
        }
        if dropped {
            *moved = 0.0;
            let place = |name: &str| screens.iter().position(|it| it.name == name);
            let displays = &mut shared.settings.displays;
            displays.sort_by_key(|(name, _)| place(name).unwrap_or(usize::MAX));
        }
        if let Some(screen) = screens.iter().find(|it| it.name == *chosen) {
            widgets::card(ui, |ui| size(ui, &mut shared.settings, screen));
        }
    }

    fn keyboard(&mut self, ui: &mut Ui, shared: &mut Shared) {
        if Bridge::Keyboard.state() != State::Unavailable {
            widgets::card(ui, |ui| bridge(ui, shared, Bridge::Keyboard));
        }
        title_with(ui, "Layouts", |ui| {
            if ui.button("Add").clicked() {
                self.open(Page::Layouts);
            }
        });
        let settings = &mut shared.settings;
        let mut change = None;
        widgets::card(ui, |ui| {
            let count = settings.layouts.len();
            for (index, id) in settings.layouts.iter().enumerate() {
                let name = self.layouts.iter().find(|it| it.0 == *id);
                widgets::row(ui, name.map_or(id, |it| &it.1), |ui| {
                    if count > 1 && icon_button(ui, "close", "Remove").clicked() {
                        change = Some((index, None));
                    }
                    if index > 0 && icon_button(ui, "up", "Move up").clicked() {
                        change = Some((index, Some(index - 1)));
                    }
                });
            }
        });
        if let Some((index, to)) = change {
            let layout = settings.layouts.remove(index);
            if let Some(to) = to {
                settings.layouts.insert(to, layout);
            }
            settings.layout = 0;
        }
        title(ui, "Key repeat");
        widgets::card(ui, |ui| {
            let (delay, rate) = &mut settings.repeat;
            let text = format!("{delay} ms");
            steps(ui, "Delay", delay, (150, 50, 17), &text);
            let text = format!("{rate} per second");
            steps(ui, "Speed", rate, (5, 5, 11), &text);
        });
        self.shortcuts(ui, shared);
    }

    /// A click on one waits for its new keys.
    fn shortcuts(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let settings = &mut shared.settings;
        title_with(ui, "Shortcuts", |ui| {
            if ui.button("Add").clicked() {
                self.open(Page::NewShortcut);
            }
            let changed = !settings.shortcuts.is_empty();
            if ui.add_enabled(changed, Button::new("Reset all")).clicked() {
                settings.reset_shortcuts();
            }
        });
        let mut set = None;
        if let (Some(index), Some(keys)) = (self.waits, shared.recorded.take()) {
            let owner = settings.shortcut_with(&keys).filter(|it| *it != index);
            match (&*keys, &self.taken) {
                ("Escape", _) => self.waits = None,
                ("Backspace", _) => set = Some((index, String::new())),
                ("Enter", Some(taken)) => set = Some((index, taken.clone())),
                _ if !is_free(&keys) => {}
                _ if owner.is_some() => self.taken = Some(keys),
                _ => set = Some((index, keys)),
            }
        }
        let mut place = Rect::NOTHING;
        widgets::card(ui, |ui| {
            for (index, (name, keys)) in settings.all_shortcuts().enumerate() {
                let size = vec2(ui.available_width(), 44.0);
                let rect = Rect::from_min_size(ui.cursor().min, size);
                let row = ui.interact(rect, Id::unique(("shortcut", index)), Sense::click());
                let ground = theme::palette(ui.visuals()).text;
                let around = rect.expand2(vec2(8.0, -3.0));
                let waits = self.waits == Some(index);
                widgets::ground(ui, &row, around, ground.gamma_multiply(0.6), waits);
                widgets::row(ui, name, |ui| {
                    if !waits {
                        return value(ui, &keys.replace(' ', " or "));
                    }
                    let is_own = index >= SHORTCUTS.len();
                    let hint = if is_own { "Remove" } else { "No keys" };
                    if icon_button(ui, "close", hint).clicked() {
                        set = Some((index, String::new()));
                    }
                    let link = theme::palette(ui.visuals()).link;
                    ui.colored_label(link, "Press the keys");
                });
                if row.clicked() && !waits {
                    (self.waits, self.taken) = (Some(index), None);
                }
                if !waits {
                    continue;
                }
                place = rect;
                if !ui.is_rect_visible(rect) {
                    ui.scroll_to_rect(rect, Some(Align::Center));
                }
                if let Some(keys) = &self.taken {
                    let owner = settings.shortcut_with(keys);
                    let owner = owner.and_then(|it| settings.all_shortcuts().nth(it));
                    let owner = owner.map_or("", |it| it.0);
                    place.max.y += 44.0;
                    widgets::row(ui, &format!("{keys} is {owner}"), |ui| {
                        if ui.button("Use it here").clicked() {
                            set = Some((index, keys.clone()));
                        }
                    });
                }
            }
            for (name, keys) in WITH_MOUSE {
                widgets::row(ui, name, |ui| value(ui, keys));
            }
        });
        let elsewhere = ui.input(|it| {
            let at = it.pointer.interact_pos();
            it.pointer.any_click() && at.is_some_and(|at| !place.contains(at))
        });
        if let Some((index, keys)) = &set {
            settings.set_shortcut(*index, keys);
            if keys.is_empty() && *index >= SHORTCUTS.len() {
                settings.own_shortcuts.remove(index - SHORTCUTS.len());
            }
        }
        if set.is_some() || elsewhere && place != Rect::NOTHING {
            self.waits = None;
        }
        shared.records = self.waits.is_some();
    }

    /// Those of these that the search finds by their names. Returns the clicked one.
    fn choose<'a>(
        &mut self,
        ui: &mut Ui,
        all: impl Iterator<Item = &'a (String, String)>,
        paint: impl Fn(&Ui, &str, Pos2),
    ) -> Option<&'a (String, String)> {
        let words = self.search.to_lowercase();
        let found = |(id, name): &&(String, String)| {
            let name = name.to_lowercase();
            words.split_whitespace().all(|it| name.contains(it)) || *id == words
        };
        let found: Vec<_> = all.filter(found).collect();
        if found.is_empty() {
            hint(ui, "Nothing found");
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut clicked = None;
        for it in found {
            let row = widgets::sidebar_item(ui, "", &it.1, false);
            paint(ui, &it.0, row.rect.left_center() + vec2(16.0, 0.0));
            if row.clicked() {
                clicked = Some(it);
            }
        }
        clicked
    }

    fn new_layout(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let layouts = std::mem::take(&mut self.layouts);
        let chosen = &mut shared.settings.layouts;
        let new = layouts.iter().filter(|it| !chosen.contains(&it.0));
        if let Some((id, _)) = self.choose(ui, new, |_, _, _| {}) {
            chosen.push(id.clone());
            self.open(Page::Keyboard);
        }
        self.layouts = layouts;
    }

    /// For an app, or for a command, which is typed into the search.
    fn new_shortcut(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let entries = &shared.entries;
        let apps = entries
            .all()
            .iter()
            .map(|it| (it.id.clone(), it.name.clone()));
        let mut all: Vec<_> = apps.collect();
        let command = self.search.trim();
        if !command.is_empty() {
            all.push((String::new(), format!("Run \u{201c}{command}\u{201d}")));
        }
        let command = command.to_string();
        let clicked = self.choose(ui, all.iter(), |ui, id, at| {
            let rect = Rect::from_center_size(at, Vec2::splat(20.0));
            match entries.get(id) {
                Some(it) => pictures::paint(ui.painter(), &[&it.icon], &it.name, rect),
                None => {
                    let color = theme::palette(ui.visuals()).link;
                    icons::paint(ui, "terminal", at, 18.0, color);
                }
            }
        });
        if let Some((id, name)) = clicked {
            let app = entries.get(id).map(|it| it.id.clone());
            let own = &mut shared.settings.own_shortcuts;
            own.push(OwnShortcut {
                name: if app.is_some() { name.clone() } else { command },
                app,
                keys: String::new(),
            });
            let index = SHORTCUTS.len() + own.len() - 1;
            self.open(Page::Keyboard);
            (self.waits, self.taken) = (Some(index), None);
        }
    }

    fn account(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let Some(account) = account::current() else {
            return;
        };
        let chosen = account::new_name().unwrap_or_else(|| account.name.clone());
        let name = self.name.get_or_insert_with(|| chosen.clone());
        let enter = widgets::card(ui, |ui| {
            widgets::row(ui, "Name", |ui| field(ui, name, false))
        });
        name.make_ascii_lowercase();
        if *name == chosen && chosen != account.name {
            let state = Some(Ok("Changes after a restart"));
            if submit(ui, "Restart desktop", true, state) {
                shared.actions.push(Action::Restart);
            }
        } else {
            let problem = account::check_name(name).err();
            let ready = problem.is_none() && *name != chosen;
            if (submit(ui, "Change name", ready, problem.map(Err)) || enter) && ready {
                // It was just checked.
                let _ = account::choose_name(name);
            }
        }
        title(ui, "Password");
        if let Some(result) = receive(&mut self.change) {
            if result.is_ok() {
                self.new_password.clear();
            }
            self.changed = Some(result);
        }
        let enter = widgets::card(ui, |ui| {
            let enter = widgets::row(ui, "New password", |ui| {
                field(ui, &mut self.new_password, !self.show_password)
            });
            widgets::row(ui, "Show password", |ui| {
                widgets::switch(ui, &mut self.show_password)
            });
            enter
        });
        let changes = self.change.is_some();
        let ready = !changes && account::check_password(&self.new_password).is_ok();
        let state = match changes {
            true => Some(Ok(bridges::waiting())),
            false => self.changed.map(|it| it.map(|()| "Password changed")),
        };
        if (submit(ui, "Change password", ready, state) || enter) && ready {
            self.changed = None;
            let (app, new) = (shared.android_app.clone(), self.new_password.clone());
            self.change = Some(on_thread(ui.ctx(), move || {
                let (done, answer) = mpsc::channel();
                let then = move |yes| _ = done.send(yes);
                device_lock::ask(&app, "Change password", "", true, then);
                match answer.recv() {
                    Ok(true) => account::change_password(&account, &new),
                    _ => Err("Not changed"),
                }
            }));
        }
    }

    fn about(&mut self, ui: &mut Ui, shared: &mut Shared) {
        if self.about.is_empty() && self.asked.is_none() {
            let app = shared.android_app.clone();
            self.asked = Some(on_thread(ui.ctx(), move || about(&app)));
        }
        if let Some(about) = receive(&mut self.asked) {
            self.about = about;
        }
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let bear = icons::bear(ui.ctx(), 72.0);
            let color = theme::palette(ui.visuals()).text;
            let size = Vec2::splat(72.0);
            ui.add(Image::new(&bear).tint(color).fit_to_exact_size(size));
            ui.heading("Local Desktop");
            ui.weak(format!("Version {VERSION}"));
        });
        widgets::card(ui, |ui| {
            for (name, text) in &self.about {
                widgets::row(ui, name, |ui| value(ui, text));
            }
            widgets::row(ui, "Website", |ui| {
                if ui.link("localdesktop.github.io").clicked() {
                    let open = phone::open("https://localdesktop.github.io");
                    shared.actions.push(open);
                }
            });
        });
    }
}

fn general(ui: &mut Ui, shared: &mut Shared) {
    widgets::card(ui, |ui| {
        let settings = &mut shared.settings;
        widgets::row(ui, "Dark mode", |ui| {
            if widgets::switch(ui, &mut settings.is_dark()).changed() {
                settings.toggle_dark();
            }
        });
        widgets::row(ui, "Accent color", |ui| accents(ui, settings));
        widgets::row(ui, "Dock position", |ui| {
            let all = [
                ("", "Left", true),
                ("", "Bottom", true),
                ("", "Right", true),
            ];
            let chosen = match settings.dock_position {
                DockPosition::Left => 0,
                DockPosition::Bottom => 1,
                DockPosition::Right => 2,
            };
            if let Some(chosen) = widgets::segments(ui, &all, Some(chosen)) {
                settings.dock_position = match chosen {
                    0 => DockPosition::Left,
                    1 => DockPosition::Bottom,
                    _ => DockPosition::Right,
                };
            }
        });
        widgets::row(ui, "Apply dock position in portrait on phone", |ui| {
            ui.checkbox(&mut settings.dock_in_portrait, "");
        });
        widgets::row(ui, "Hide the dock when a window needs its place", |ui| {
            widgets::switch(ui, &mut settings.hide_dock);
        });
        widgets::row(ui, "Window buttons", |ui| {
            let all = [("", "Windows", true), ("", "Mac", true)];
            let chosen = usize::from(settings.mac_buttons);
            if let Some(chosen) = widgets::segments(ui, &all, Some(chosen)) {
                settings.mac_buttons = chosen == 1;
            }
        });
        let words = &shared.entries.language.words;
        if settings.english_apps || !words.starts_with("en_") {
            widgets::row(ui, "Linux apps in English", |ui| {
                widgets::switch(ui, &mut settings.english_apps);
            });
        }
        if let [screen] = &shared.screens[..] {
            size(ui, settings, screen);
        }
        desktop_folder(ui, shared);
    });
    widgets::card(ui, |ui| {
        widgets::row(ui, "Volume", |ui| {
            let size = vec2(ui.available_width().min(260.0), 36.0);
            let left_to_right = Layout::left_to_right(Align::Center);
            ui.allocate_ui_with_layout(size, left_to_right, widgets::volume);
        });
        widgets::row(ui, "Wireless display", |ui| {
            if ui.button("Connect").clicked() {
                wireless_display::open(&shared.android_app);
            }
        });
    });
    widgets::card(ui, |ui| {
        widgets::row(ui, "More in Android settings", |ui| {
            if ui.button("Open").clicked() {
                bridges::open(&shared.android_app, &bridges::APP);
            }
        });
    });
}

fn mouse(ui: &mut Ui, shared: &mut Shared) {
    let settings = &mut shared.settings;
    widgets::card(ui, |ui| {
        let on_phone = shared.screens.iter().any(|it| it.id == PHONE);
        if on_phone {
            widgets::row(ui, "Use the screen as a trackpad", |ui| {
                widgets::switch(ui, &mut settings.trackpad);
            });
        }
        if on_phone && !settings.trackpad {
            // Android moves the pointer there.
            widgets::row(ui, bridges::POINTER.name, |ui| {
                if ui.button("Open").clicked() {
                    bridges::open(&shared.android_app, &bridges::POINTER);
                }
                value(ui, "In Android");
            });
        } else {
            let speed = &mut settings.pointer_speed;
            steps(ui, bridges::POINTER.name, speed, (0, 1, FASTEST), "");
        }
        widgets::row(ui, "Natural scrolling with a mouse", |ui| {
            widgets::switch(ui, &mut settings.natural_mouse);
        });
        widgets::row(ui, "Natural scrolling with a touchpad", |ui| {
            widgets::switch(ui, &mut settings.natural_touchpad);
        });
    });
}

fn phone(ui: &mut Ui, shared: &mut Shared) {
    widgets::card(ui, |ui| {
        for it in Bridge::ALL {
            bridge(ui, shared, it);
        }
        widgets::row(ui, "Android apps in Applications", |ui| {
            widgets::switch(ui, &mut shared.settings.android_apps);
        });
    });
    title(ui, "In Android");
    widgets::card(ui, |ui| {
        ui.add_space(6.0);
        for door in DOORS {
            if widgets::sidebar_item(ui, door.symbol, door.name, false).clicked() {
                bridges::open(&shared.android_app, door);
            }
        }
        ui.add_space(6.0);
    });
}

fn bridge(ui: &mut Ui, shared: &Shared, bridge: Bridge) {
    let state = bridge.state();
    if state == State::Unavailable {
        return;
    }
    let text = match state {
        State::On => "Change",
        _ => "Connect",
    };
    widgets::row(ui, bridge.about().name, |ui| {
        if ui.button(text).clicked() {
            bridges::connect(&shared.android_app, bridge, None);
        }
        match state {
            State::On => value(ui, "Connected"),
            State::Waiting => value(ui, bridges::waiting()),
            _ => {}
        }
    });
}

/// A slider from `least` on, with so many steps of this size.
fn steps(
    ui: &mut Ui,
    title: &str,
    value: &mut i32,
    (least, step, max): (i32, i32, i32),
    text: &str,
) {
    widgets::row(ui, title, |ui| {
        let size = vec2(ui.available_width().min(300.0), 36.0);
        let right_to_left = Layout::right_to_left(Align::Center);
        ui.allocate_ui_with_layout(size, right_to_left, |ui| {
            let mut at = (*value - least) / step;
            if !text.is_empty() {
                let (rect, _) = ui.allocate_exact_size(vec2(96.0, 32.0), Sense::hover());
                let muted = theme::palette(ui.visuals()).muted;
                widgets::text(ui, rect, Align2::RIGHT_CENTER, text, theme::font(), muted);
            }
            if widgets::slider(ui, &mut at, max).changed() {
                *value = least + at * step;
            }
        });
    });
}

/// Of everything on this screen.
fn size(ui: &mut Ui, settings: &mut Settings, screen: &Screen) {
    widgets::row(ui, "Size", |ui| {
        let pixels = screen.width.min(screen.height) as f32;
        let larger = pixels / (screen.scale + SIZE_STEP) >= SMALLEST;
        let steps = [
            ("minus", "Smaller", screen.scale > 0.75),
            ("plus", "Larger", larger),
        ];
        let extra = settings.extra_scale(&screen.name);
        match widgets::segments(ui, &steps, None) {
            Some(0) => *extra -= SIZE_STEP,
            Some(_) => *extra += SIZE_STEP,
            None => {}
        }
        value(ui, &format!("{:.0}%", screen.scale * 100.0));
    });
}

/// Its files are on the desktop.
fn desktop_folder(ui: &mut Ui, shared: &mut Shared) {
    let Some(linux) = Linux::new() else { return };
    let chosen = shared.settings.desktop.as_ref();
    let chosen = chosen.map(|it| linux.home.join(it));
    widgets::row(ui, "Desktop folder", |ui| {
        let name = chosen.as_ref().map_or("None".into(), |it| files::name(it));
        let mark = |chosen, symbol| Some(if chosen { "check" } else { symbol });
        Popup::menu(&ui.button(name)).show(|ui| {
            if menu_line(ui, mark(chosen.is_none(), ""), "None", "") {
                shared.actions.push(files::choose(&linux, None));
            }
            for (symbol, folder) in files::offers(&linux, chosen.as_deref()) {
                let symbol = mark(chosen.as_ref() == Some(&folder), symbol);
                if menu_line(ui, symbol, &files::name(&folder), "") {
                    let choose = files::choose(&linux, Some(&folder));
                    shared.actions.push(choose);
                }
            }
        });
        if chosen.is_some_and(|it| !linux.is_closed(&it) && !linux.content(&it).is_dir()) {
            value(ui, "Not found");
        }
    });
}

/// A dot for each, with a white one in what is chosen.
fn accents(ui: &mut Ui, settings: &mut Settings) {
    ui.spacing_mut().item_spacing.x = 0.0;
    let android = settings.android_accent.map(|it| (ANDROID, it));
    let all = theme::ACCENTS.into_iter().rev().chain(android);
    // The row starts at the right, where the last one ends with it.
    for (index, (name, color)) in all.enumerate() {
        let width = if index == 0 { 23.0 } else { 28.0 };
        let (rect, response) = ui.allocate_exact_size(vec2(width, 36.0), Sense::click());
        let (center, painter) = (rect.left_center() + vec2(14.0, 0.0), ui.painter());
        painter.circle_filled(center, 9.0, color);
        if settings.accent == name {
            painter.circle_filled(center, 3.5, theme::LIGHT);
        } else if response.hovered() {
            let line = Stroke::new(2.0, color.gamma_multiply(0.5));
            painter.circle_stroke(center, 11.5, line);
        }
        let hint = match name {
            ANDROID => "Same as Android".into(),
            _ => name[..1].to_uppercase() + &name[1..],
        };
        if response.on_hover_text(hint).clicked() {
            settings.accent = name.into();
        }
    }
}

/// Returns whether Enter was pressed in it.
fn field(ui: &mut Ui, text: &mut String, hidden: bool) -> bool {
    let field = widgets::field(ui, text, "", hidden);
    field.lost_focus() && ui.input(|it| it.key_pressed(Key::Enter))
}

/// A line outside of cards, as wide as their rows.
fn line<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let frame = Frame::new().inner_margin(Margin::symmetric(12, 0));
    frame.show(ui, |ui| ui.horizontal(add).inner).inner
}

/// A button below a card, and how things are. Returns whether it was clicked.
fn submit(ui: &mut Ui, text: &str, ready: bool, state: Option<Result<&str, &str>>) -> bool {
    let buttons = |ui: &mut Ui| {
        let button = ui.add_enabled_ui(ready, |ui| widgets::primary_button(ui, text));
        match state {
            Some(Ok(state)) => _ = ui.label(state),
            Some(Err(problem)) => _ = ui.colored_label(ui.visuals().error_fg_color, problem),
            None => {}
        }
        button.inner.clicked()
    };
    let right_to_left = Layout::right_to_left(Align::Center);
    line(ui, |ui| ui.with_layout(right_to_left, buttons).inner)
}

/// Above a card.
pub(super) fn title(ui: &mut Ui, text: &str) {
    title_with(ui, text, |_| {});
}

/// The same, with buttons for all of the card.
fn title_with(ui: &mut Ui, text: &str, buttons: impl FnOnce(&mut Ui)) {
    line(ui, |ui| {
        ui.label(RichText::new(text).font(theme::bold_font()));
        ui.with_layout(Layout::right_to_left(Align::Center), buttons);
    });
}

/// Where a list has no rows.
pub(super) fn hint(ui: &mut Ui, text: &str) {
    line(ui, |ui| ui.weak(text));
}

pub(super) fn value(ui: &mut Ui, text: &str) {
    let muted = theme::palette(ui.visuals()).muted;
    ui.add(Label::new(RichText::new(text).color(muted)).truncate());
}

/// `None` as long as it isn't done.
pub(super) fn receive<T>(from: &mut Option<Receiver<T>>) -> Option<T> {
    let result = from.as_ref()?.try_recv();
    if !matches!(result, Err(TryRecvError::Empty)) {
        *from = None;
    }
    result.ok()
}

pub(super) fn on_thread<T: Send + 'static>(
    ctx: &Context,
    work: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (done, result) = mpsc::channel();
    let ctx = ctx.clone();
    thread::spawn(move || {
        let _ = done.send(work());
        ctx.request_repaint();
    });
    result
}

fn about(android_app: &android_activity::AndroidApp) -> Vec<(&'static str, String)> {
    let mut about = vec![("Linux", "Arch Linux ARM".into())];
    if let Some((model, version)) = system::device(android_app) {
        about.extend([("Android", version), ("Device", model)]);
    }
    if let Some((used, free)) = system::storage(android_app) {
        let gigabytes = |bytes| format!("{:.1} GB", bytes as f64 / 1e9);
        about.extend([
            ("Used by Linux", gigabytes(used)),
            ("Free space", gigabytes(free)),
        ]);
    }
    about
}

/// All that Linux has, by name.
fn layouts() -> Vec<(String, String)> {
    let list = Path::new(arch_fs_root()).join("usr/share/xkeyboard-config-2/rules/evdev.lst");
    let list = fs::read_to_string(list).unwrap_or_default();
    let mut section = "";
    let mut layouts = Vec::new();
    for line in list.lines() {
        if let Some(name) = line.strip_prefix("! ") {
            section = name;
        } else if let Some((id, name)) = line.trim().split_once(' ') {
            let name = name.trim_start();
            match (section, name.split_once(": ")) {
                ("layout", _) if id != "custom" => layouts.push((id.into(), name.into())),
                ("variant", Some((layout, name))) => {
                    layouts.push((format!("{layout}:{id}"), name.into()));
                }
                _ => {}
            }
        }
    }
    layouts.sort_by(|a: &(String, String), b| a.1.cmp(&b.1));
    layouts.insert(0, (ANDROID.into(), "Same as Android".into()));
    layouts
}
