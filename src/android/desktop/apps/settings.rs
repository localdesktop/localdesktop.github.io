//! What can be changed about the desktop.

use std::{
    fs,
    path::Path,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

use egui::{
    pos2, vec2, Align, Align2, Context, Frame, Id, Image, Key, Label, Layout, Margin, Rect,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Vec2,
};

use super::App;
use crate::{
    android::{
        bridges::{self, Bridge, State, DOORS},
        desktop::{
            server::Screen,
            settings::{Settings, ANDROID},
            shell::{
                icons,
                layout::Chrome,
                shortcuts::SHORTCUTS,
                theme,
                widgets::{self, icon_button},
                Action, Shared,
            },
            system,
        },
        proot::account,
        wireless_display,
    },
    core::config::{arch_fs_root, VERSION},
};

/// Of the groups on a page, which are in the middle of wider windows.
const WIDTH: f32 = 640.0;
/// In pixels per point.
const SIZE_STEP: f32 = 0.25;
/// The screen stays at least this many points wide and high.
const SMALLEST: f32 = 320.0;

#[derive(Clone, Copy, Default, PartialEq)]
enum Page {
    #[default]
    General,
    Displays,
    Keyboard,
    Layouts,
    Phone,
    Account,
    About,
}

const PAGES: [(Page, &str); 6] = [
    (Page::General, "settings"),
    (Page::Displays, "display"),
    (Page::Keyboard, "keyboard"),
    (Page::Phone, "phone"),
    (Page::Account, "user"),
    (Page::About, "info"),
];

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Displays => "Displays",
            Self::Keyboard => "Keyboard",
            Self::Layouts => "Layout",
            Self::Phone => "Phone",
            Self::Account => "Account",
            Self::About => "About",
        }
    }
}

/// How `Settings::layout` calls it, and its name.
type KeyLayout = (String, String);

#[derive(Default)]
pub struct SettingsPage {
    page: Page,
    sidebar: bool,
    /// The name of the chosen one, and how far it is dragged to the side.
    display: (String, f32),
    layouts: Vec<KeyLayout>,
    search: String,
    focus_search: bool,
    new_password: String,
    show_password: bool,
    change: Option<Receiver<Result<(), &'static str>>>,
    /// How the last change of the password went.
    changed: Option<Result<(), &'static str>>,
    about: Vec<(&'static str, String)>,
    asked: Option<Receiver<Vec<(&'static str, String)>>>,
}

impl App for SettingsPage {
    fn ui(&mut self, ui: &mut Ui, shared: &mut Shared, chrome: Chrome) {
        let several = shared.screens.len() > 1;
        if self.page == Page::Displays && !several {
            self.open(Page::General);
        }
        let content = UiBuilder::new().max_rect(Chrome::content(ui));
        let scrolled = self.page(&mut ui.new_child(content), shared);
        let mut toolbar = chrome.toolbar(ui, scrolled, &mut self.sidebar);
        let title = self.page.title();
        if self.page == Page::Layouts {
            if icon_button(&mut toolbar, "back", "Back").clicked() {
                self.open(Page::Keyboard);
            }
        } else if !Chrome::is_narrow(ui) {
            toolbar.add_space(8.0);
        }
        toolbar.add_space(4.0);
        toolbar.heading(title);
        if let Some(mut sidebar) = chrome.sidebar(ui, &mut self.sidebar) {
            ScrollArea::vertical().show(&mut sidebar, |ui| self.pages(ui, several));
        }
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
            Page::Layouts => Page::Keyboard,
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
        self.new_password.clear();
        self.changed = None;
        self.search.clear();
        self.focus_search = page == Page::Layouts;
    }

    /// Returns whether it is scrolled.
    fn page(&mut self, ui: &mut Ui, shared: &mut Shared) -> bool {
        let page = self.page;
        let gap = ((ui.available_width() - WIDTH) / 2.0).max(20.0);
        let column = |ui: &Ui| {
            let room = ui.available_rect_before_wrap();
            UiBuilder::new().max_rect(room.shrink2(vec2(gap, 0.0)))
        };
        if page == Page::Layouts {
            let column = column(ui);
            return self.layouts(&mut ui.new_child(column), shared);
        }
        let area = ScrollArea::vertical().id_salt(page.title());
        let shown = area.auto_shrink(false).show(ui, |ui| {
            let column = column(ui);
            ui.scope_builder(column, |ui| {
                ui.spacing_mut().item_spacing.y = 12.0;
                match page {
                    Page::General => general(ui, shared),
                    Page::Phone => phone(ui, shared),
                    Page::Displays => self.displays(ui, shared),
                    Page::Account => self.account(ui),
                    Page::About => self.about(ui, shared),
                    Page::Keyboard | Page::Layouts => self.keyboard(ui, shared),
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

    fn keyboard(&mut self, ui: &mut Ui, shared: &Shared) {
        if self.layouts.is_empty() {
            self.layouts = layouts();
        }
        let layout = shared.settings.layout();
        let name = self.layouts.iter().find(|(id, _)| id == layout);
        let name = name.map_or(layout, |(_, name)| name).to_string();
        widgets::card(ui, |ui| {
            widgets::row(ui, "Layout", |ui| {
                if ui.button("Change").clicked() {
                    self.open(Page::Layouts);
                }
                value(ui, &name);
            });
            bridge(ui, shared, Bridge::Keyboard);
        });
        title(ui, "Shortcuts");
        widgets::card(ui, |ui| {
            for (keys, what) in SHORTCUTS {
                widgets::row(ui, what, |ui| value(ui, keys));
            }
        });
    }

    fn layouts(&mut self, ui: &mut Ui, shared: &mut Shared) -> bool {
        let id = Id::unique("search layouts");
        let search = widgets::search_field(ui, id, &mut self.search, ui.available_width());
        if std::mem::take(&mut self.focus_search) {
            search.request_focus();
        }
        ui.add_space(6.0);
        let words = self.search.to_lowercase();
        let found = |(id, name): &&KeyLayout| {
            let name = name.to_lowercase();
            words.split_whitespace().all(|it| name.contains(it)) || *id == words
        };
        let found: Vec<_> = self.layouts.iter().filter(found).collect();
        if found.is_empty() {
            ui.weak("Nothing found");
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let area = ScrollArea::vertical().auto_shrink(false);
        let shown = area.show_rows(ui, 32.0, found.len(), |ui, rows| {
            for (id, name) in &found[rows] {
                let chosen = shared.settings.layout() == id;
                let symbol = if chosen { "check" } else { "" };
                if widgets::sidebar_item(ui, symbol, name, chosen).clicked() {
                    shared.settings.layout = Some(id.clone());
                    // To try it out.
                    self.focus_search = true;
                }
            }
        });
        shown.state.clamped_offset().y > 0.0
    }

    fn account(&mut self, ui: &mut Ui) {
        let Some(account) = account::current() else {
            return;
        };
        widgets::card(ui, |ui| {
            widgets::row(ui, "Name", |ui| value(ui, &account.name));
        });
        title(ui, "Password");
        if let Some(result) = receive(&mut self.change) {
            if result.is_ok() {
                self.new_password.clear();
            }
            self.changed = Some(result);
        }
        let ready =
            self.change.is_none() && account::check(&account.name, &self.new_password).is_ok();
        let mut submit = false;
        widgets::card(ui, |ui| {
            widgets::row(ui, "New password", |ui| {
                let field = TextEdit::singleline(&mut self.new_password)
                    .password(!self.show_password)
                    .background_color(theme::palette(ui.visuals()).paper)
                    .margin(Margin::symmetric(8, 6))
                    .desired_width(200.0);
                let field = ui.add(field);
                submit = field.lost_focus() && ui.input(|it| it.key_pressed(Key::Enter));
            });
            widgets::row(ui, "Show password", |ui| {
                widgets::switch(ui, &mut self.show_password)
            });
        });
        let row = vec2(ui.available_width(), 28.0);
        ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
            let text = if self.change.is_some() {
                "Changing"
            } else {
                "Change password"
            };
            let button = ui.add_enabled_ui(ready, |ui| widgets::primary_button(ui, text));
            submit |= button.inner.clicked();
            match self.changed {
                Some(Ok(())) => ui.label("Password changed"),
                Some(Err(problem)) => ui.colored_label(ui.visuals().error_fg_color, problem),
                None => return,
            };
        });
        if submit && ready {
            self.changed = None;
            let new = self.new_password.clone();
            let change = move || account::change_password(&account, &new);
            self.change = Some(on_thread(ui.ctx(), change));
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
                    let open = "xdg-open https://localdesktop.github.io";
                    shared.actions.push(Action::Run(open.into()));
                }
            });
        });
    }
}

fn general(ui: &mut Ui, shared: &mut Shared) {
    let settings = &mut shared.settings;
    widgets::card(ui, |ui| {
        widgets::row(ui, "Dark mode", |ui| {
            if widgets::switch(ui, &mut settings.is_dark()).changed() {
                settings.toggle_dark();
            }
        });
        widgets::row(ui, "Accent color", |ui| accents(ui, settings));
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
        if let [screen] = &shared.screens[..] {
            size(ui, settings, screen);
        }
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

fn phone(ui: &mut Ui, shared: &Shared) {
    widgets::card(ui, |ui| {
        for it in Bridge::ALL {
            bridge(ui, shared, it);
        }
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

/// Above a card.
fn title(ui: &mut Ui, text: &str) {
    let margin = Margin {
        left: 12,
        top: 6,
        ..Margin::ZERO
    };
    let text = RichText::new(text).font(theme::bold_font());
    Frame::new()
        .inner_margin(margin)
        .show(ui, |ui| ui.label(text));
}

fn value(ui: &mut Ui, text: &str) {
    let muted = theme::palette(ui.visuals()).muted;
    ui.add(Label::new(RichText::new(text).color(muted)).truncate());
}

/// `None` as long as it isn't done.
fn receive<T>(from: &mut Option<Receiver<T>>) -> Option<T> {
    let result = from.as_ref()?.try_recv();
    if !matches!(result, Err(TryRecvError::Empty)) {
        *from = None;
    }
    result.ok()
}

fn on_thread<T: Send + 'static>(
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
fn layouts() -> Vec<KeyLayout> {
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
    layouts.sort_by(|a: &KeyLayout, b| a.1.cmp(&b.1));
    layouts
}
