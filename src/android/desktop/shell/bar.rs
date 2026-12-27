//! The bar at the top of the screen: the menus of the app in front, and the status. It lies on the
//! wallpaper, whose upper end is dark enough for light text.

use std::time::{Duration, Instant};

use egui::{
    vec2, Align, Area, AsIdSalt, Context, FontId, Id, Image, Layout, Order, Popup, Rect, Response,
    ScrollArea, Sense, SetOpenCommand, Ui, UiBuilder,
};
use wayland_server::Resource;

use super::{
    agents, calendar, frame, icons, in_use,
    launcher::{app_menu, window_list},
    screenshot::Subject,
    status, theme, widgets, Action, Shell,
};
use crate::android::desktop::{
    apps::OurApp,
    dbus::{menus::Source, Bus},
    menus::{self, Command, Item, Menu},
    server::{Screen, Server},
    windows::{Content, Window},
};

/// Of the space it takes from the windows.
pub const HEIGHT: f32 = 36.0;
const BEAR: f32 = 52.0;
/// Around what is lit, also at the edge of the screen.
const EDGE: f32 = 4.0;
/// A menu waits this long for its app at most.
const LONGEST_WAIT: Duration = Duration::from_millis(150);

#[derive(Default)]
pub struct Bar {
    /// The menu that is open. While one is, the pointer opens the others.
    open: Option<Id>,
    /// The one that waits for its app, and since when.
    waiting: Option<(Id, Instant)>,
    /// The ids of the screens where a window is below it in this pass, not only the wallpaper.
    pub covered: Vec<i32>,
}

impl Bar {
    /// `waits`: whether its app still fills it. `content` hears whether it opens in this pass.
    fn menu(
        &mut self,
        title: &Response,
        waits: impl Fn() -> bool,
        content: impl FnOnce(&mut Ui, bool),
    ) {
        let id = Popup::default_response_id(title);
        let screen = title.ctx.content_rect();
        let switches = title.hovered() && self.open.is_some_and(|it| it != id);
        // Not from the bar of another screen.
        let switches = switches && screen.intersects(title.rect);
        let below = title
            .rect
            .with_min_x(title.rect.left().max(screen.left() + EDGE));
        let popup = Popup::menu(title).anchor(below).gap(2.0);
        let popup = match switches {
            true => popup.open_memory(Some(SetOpenCommand::Bool(true))),
            false => popup,
        };
        self.show(popup, id, waits, content);
    }

    /// It is seen once its app has filled it, so that it doesn't change its size then.
    pub(super) fn show(
        &mut self,
        popup: Popup,
        id: Id,
        waits: impl Fn() -> bool,
        content: impl FnOnce(&mut Ui, bool),
    ) {
        let ctx = popup.ctx().clone();
        let waiting = self.waiting.filter(|it| it.0 == id);
        if let Some((_, since)) = waiting {
            let rest = LONGEST_WAIT.saturating_sub(since.elapsed());
            if waits() && !rest.is_zero() {
                ctx.request_repaint_after(rest);
            } else {
                // This pass measures it, the next one shows it.
                self.waiting = None;
                ctx.request_repaint();
            }
        }
        let opens = self.open != Some(id);
        let popup = popup.sizing_pass(waiting.is_some());
        if popup.show(|ui| content(ui, opens)).is_some() {
            self.open = Some(id);
            if opens && waits() {
                self.waiting = Some((id, Instant::now()));
            }
        } else if self.open == Some(id) {
            (self.open, self.waiting) = (None, None);
        }
    }
}

impl Shell {
    pub(super) fn bars(&mut self, ctx: &Context, server: &mut Server) {
        // The icon of a program goes with its menu open when it is told to quit there.
        self.bar.open.take_if(|it| !Popup::is_id_open(ctx, *it));
        for screen in server.screens.clone() {
            self.bar(ctx, server, &screen);
        }
    }

    fn bar(&mut self, ctx: &Context, server: &mut Server, screen: &Screen) {
        let bottom = server.in_sight(screen).top();
        if bottom == 0.0 {
            return;
        }
        let covered = self.bar.covered.contains(&screen.id);
        let solid = ctx.animate_bool(Id::unique(("solid bar", screen.id)), covered);
        let bar = screen.rect().with_max_y(HEIGHT);
        let bar = bar.translate(vec2(0.0, bottom - HEIGHT));
        Area::new(Id::unique(("bar", screen.id)))
            .order(Order::Foreground)
            .default_size(bar.size())
            .fixed_pos(bar.min)
            .constrain_to(screen.rect())
            .constrain(false)
            .show(ctx, |ui| {
                ui.allocate_rect(bar, Sense::click());
                let ground = theme::PANEL.gamma_multiply(solid);
                ui.painter().rect_filled(bar, 0.0, ground);
                ui.spacing_mut().item_spacing.x = 0.0;
                let layout = Layout::right_to_left(Align::Center);
                let mut right = ui.new_child(UiBuilder::new().max_rect(bar).layout(layout));
                calendar::button(&mut right);
                status::button(&mut right, &mut self.shared, &mut self.notices);
                in_use::symbols(&mut right, &mut self.shared.actions);
                agents::signs(&mut right, &mut self.shared);
                let settings = &mut self.shared.settings;
                if let Some(sign) = settings.layout_sign() {
                    let room = right.available_width();
                    let layout = title(&mut right, "layout", &sign, theme::font(), room);
                    if layout.clicked() {
                        settings.next_layout();
                    }
                    layout.on_hover_text("Next keyboard layout");
                }
                self.tray(&mut right, screen);
                let left = right.available_rect_before_wrap();
                let layout = Layout::left_to_right(Align::Center);
                let mut ui = ui.new_child(UiBuilder::new().max_rect(left).layout(layout));
                self.bear(&mut ui, server);
                if let Some(window) = server.front_window(screen.id) {
                    self.menus(&mut ui, server, window);
                }
            });
    }

    /// What isn't about an app.
    fn bear(&mut self, ui: &mut Ui, server: &mut Server) {
        let bear = button(ui, "bear", BEAR);
        let size = vec2(24.0, 24.0);
        let picture = icons::bear(ui.ctx(), size.x);
        let center = bear.rect.center() + vec2(EDGE / 2.0, 0.0);
        let rect = Rect::from_center_size(center, size);
        Image::new(&picture).paint_at(ui, rect);
        let (mut overview, mut clipboard, mut list) = (false, false, false);
        self.bar.menu(
            &bear,
            || false,
            |ui, _| {
                let settings = &self.shared.settings;
                let item =
                    |ui: &mut Ui, name| widgets::menu_line(ui, None, name, settings.keys_of(name));
                if item(ui, "Applications") {
                    self.launcher.open = true;
                }
                overview = item(ui, "All windows");
                clipboard = item(ui, "Clipboard");
                widgets::submenu(ui, None, "Screenshot", |ui| {
                    for (text, name, subject) in [
                        ("Screen", "Screenshot", Subject::Screen),
                        ("Window", "Screenshot of the window", Subject::Front),
                        ("Part", "Screenshot of a part", Subject::Choice),
                    ] {
                        if widgets::menu_line(ui, None, text, settings.keys_of(name)) {
                            self.shared.actions.push(Action::Screenshot(subject));
                        }
                    }
                });
                if item(ui, "Settings") {
                    self.shared.actions.push(Action::Open(OurApp::Settings));
                }
                list = widgets::menu_item(ui, "Force quit");
                widgets::menu_gap(ui);
                if widgets::menu_item(ui, "Restart desktop") {
                    self.shared.actions.push(Action::Restart);
                }
                if widgets::menu_item(ui, "Quit") {
                    self.shared.actions.push(Action::Quit);
                }
            },
        );
        if overview {
            self.overview(server);
        }
        if clipboard {
            self.toggle_clipboard(server, false);
        }
        if list {
            self.open_list(server);
        }
    }

    fn menus(&mut self, ui: &mut Ui, server: &Server, window: &Window) {
        let shared = &mut self.shared;
        let bus = &mut self.notices.bus;
        let (id, entry) = shared.entries.app_of(window);
        let entry = entry.cloned();
        let mut windows = server.main_windows();
        windows.retain(|it| shared.entries.app_of(it).0 == id);
        let (source, mut menus) = match &window.content {
            Content::App(app) => (None, app.borrow().menus(shared)),
            Content::Client(client) => {
                let surface = server.surfaces.get(&client.surface.id());
                let source = surface.and_then(|it| it.menus.as_ref());
                let menus = source.map(|it| bus.menus(it)).unwrap_or_default();
                let terminal = entry.as_ref().is_some_and(|it| it.is_terminal);
                match menus.is_empty() {
                    true => (source, menus::usual(terminal)),
                    false => (source, menus),
                }
            }
        };
        // Some apps have one of their own. Ours goes with it.
        let is_theirs = |it: &Menu| matches!(&*it.title, "Window" | "Windows");
        let theirs = menus.iter().position(is_theirs);
        let theirs = theirs.map(|at| menus.remove(at));
        let name = match &entry {
            Some(entry) => entry.name.clone(),
            None if window.app_id.is_empty() => window.title(),
            None => window.app_id.clone(),
        };
        let room = ui.available_width();
        let bold = theme::bold_font();
        let titles = menus.iter().map(|it| it.title.as_str());
        let widths = titles
            .chain(["Window"])
            .map(|it| title_width(ui, it, theme::font()));
        let widths: f32 = widths.sum();
        // On a phone they are in the first menu.
        let fits = title_width(ui, &name, bold.clone()) + widths <= room;

        let mut chosen = Vec::new();
        let waits = || source.is_some_and(|it| bus.is_awaited(it));
        let window_menu = |ui: &mut Ui, opens, chosen: &mut _, settings: &_, actions: &mut _| {
            ui.spacing_mut().indent = theme::SYMBOL_INDENT;
            frame::menu_items(ui, server, settings, window, actions);
            widgets::menu_gap(ui);
            // Theirs has a list of windows too.
            match &theirs {
                Some(menu) => items(ui, opens, menu, source, bus, chosen),
                None => window_list(ui, &windows, Some(window.id), actions),
            }
        };
        let app = title(ui, "app", &name, bold, room);
        self.bar.menu(&app, waits, |ui, opens| {
            if !fits {
                if let (Some(source), true) = (source, opens) {
                    let menus: Vec<_> = menus.iter().cloned().map(Item::Menu).collect();
                    bus.open_menu(source, None, &menus);
                }
                for menu in &menus {
                    widgets::submenu(ui, None, &menu.title, |ui| {
                        items(ui, ui.is_sizing_pass(), menu, source, bus, &mut chosen);
                    });
                }
                widgets::submenu(ui, None, "Window", |ui| {
                    let opens = ui.is_sizing_pass();
                    window_menu(
                        ui,
                        opens,
                        &mut chosen,
                        &shared.settings,
                        &mut shared.actions,
                    );
                });
                widgets::menu_gap(ui);
            }
            app_menu(ui, entry.as_deref(), &windows, shared);
        });
        if fits {
            for (index, menu) in menus.iter().enumerate() {
                let title = title(ui, index, &menu.title, theme::font(), room);
                self.bar.menu(&title, waits, |ui, opens| {
                    items(ui, opens, menu, source, bus, &mut chosen);
                });
            }
            let title = title(ui, "window", "Window", theme::font(), room);
            self.bar.menu(&title, waits, |ui, opens| {
                window_menu(
                    ui,
                    opens,
                    &mut chosen,
                    &shared.settings,
                    &mut shared.actions,
                );
            });
        }
        for command in chosen {
            match (command.remote, source) {
                (Some(remote), Some(source)) => bus.choose(source, &remote),
                _ => {
                    // The one with the keys may be on another screen.
                    if server.focus.map(|it| server.main_window(it)) != Some(window.id) {
                        shared.actions.push(Action::Raise(window.id));
                    }
                    shared.actions.push(Action::Press(command.keys));
                }
            }
        }
    }
}

/// `opens`: this is the first pass that has it.
pub(super) fn items(
    ui: &mut Ui,
    opens: bool,
    menu: &Menu,
    source: Option<&Source>,
    bus: &Bus,
    chosen: &mut Vec<Command>,
) {
    if let (Some(source), true) = (source, opens) {
        bus.open_menu(source, menu.remote.as_ref(), &menu.items);
    }
    let is_checked = |it: &Item| matches!(it, Item::Command(it) if it.checked);
    let symbol = menu.items.iter().any(is_checked).then_some("");
    let room = ui.ctx().content_rect().height() - HEIGHT - 24.0;
    let area = ScrollArea::vertical().max_height(room);
    // Or egui's size for new areas would cut long menus off.
    area.min_scrolled_height(room).show(ui, |ui| {
        for item in &menu.items {
            match item {
                Item::Line => {
                    widgets::menu_gap(ui);
                }
                Item::Menu(menu) => widgets::submenu(ui, symbol, &menu.title, |ui| {
                    items(ui, ui.is_sizing_pass(), menu, source, bus, chosen);
                }),
                Item::Command(it) => {
                    let symbol = if it.checked { Some("check") } else { symbol };
                    let add = |ui: &mut Ui| widgets::menu_line(ui, symbol, &it.title, &it.keys);
                    if ui.add_enabled_ui(!it.disabled, add).inner {
                        chosen.push(it.clone());
                    }
                }
            }
        }
    });
}

const PADDING: f32 = 11.0;

fn title_width(ui: &Ui, text: &str, font: FontId) -> f32 {
    let text = widgets::line(ui, text.into(), font, theme::LIGHT, f32::INFINITY);
    text.size().x + 2.0 * PADDING
}

fn title(ui: &mut Ui, id: impl AsIdSalt, text: &str, font: FontId, room: f32) -> Response {
    let text = widgets::line(ui, text.into(), font, theme::LIGHT, room - 2.0 * PADDING);
    let response = button(ui, id, text.size().x + 2.0 * PADDING);
    let at = response.rect.center() - text.size() / 2.0;
    ui.painter().galley(at, text, theme::LIGHT);
    response
}

/// A part of the bar, still without anything on it.
pub(super) fn button(ui: &mut Ui, id: impl AsIdSalt, width: f32) -> Response {
    let (_, rect) = ui.allocate_space(vec2(width, HEIGHT));
    let response = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&response));
    let screen = ui.clip_rect().shrink2(vec2(EDGE, 0.0));
    let rect = rect.shrink2(vec2(0.0, EDGE)).intersect(screen);
    widgets::ground(ui, &response, rect, theme::LIGHT, open);
    response
}
