//! The dock at the edge of the screen: the apps the user keeps there, and those that are open.

use std::{
    f32::consts::{FRAC_2_PI, FRAC_PI_2},
    sync::Arc,
};

use egui::{
    emath::{easing, TSTransform},
    epaint::RectShape,
    lerp, pos2, vec2, Area, Context, CursorIcon, Id, Order, Popup, Pos2, Rect, RectAlign, Response,
    Sense, SetOpenCommand, Stroke, StrokeKind, Ui, Vec2,
};

use super::{
    ground,
    launcher::{app_menu, window_list},
    theme, widgets, Action, Shared, Shell,
};
use crate::android::desktop::{
    entries::Entry,
    pictures,
    server::{Screen, Server, PHONE},
    settings::{DockPosition, Settings},
    windows::{Window, WindowId},
};

/// How long an app may take to show its window, in seconds.
const PATIENCE: f64 = 15.0;
/// Seconds to come and go, and to make room.
const ANIMATION: f32 = 0.16;
/// Between the pictures, and around the dock.
const GAP: f32 = 6.0;
/// Between the pictures and the edge of the dock. Below them are the marks of open apps.
const EDGE: f32 = 6.0;
const LOWER_EDGE: f32 = 8.0;
/// For the line before the apps that aren't kept.
const LINE: f32 = 13.0;
/// How much larger the picture below the mouse is, and how many next to it are too.
const SWELL: f32 = 0.3;
const REACH: f32 = 2.5;
/// How far a finger that is held may move without carrying the app.
const SLOP: f32 = 8.0;

#[derive(Default)]
pub struct Dock {
    starting: Vec<Starting>,
    /// How many windows were of no app we know.
    unknown: usize,
    /// Where the apps of these windows are on which screen.
    places: Vec<(i32, WindowId, Pos2)>,
    /// The pointer called the one of this screen although windows cover its place.
    pub called: Option<i32>,
    /// Where the mouse was on it last.
    mouse: f32,
}

/// Where everything in the dock is.
struct Shelf {
    /// While the mouse is somewhere else.
    rect: Rect,
    position: DockPosition,
    /// The width or height of an app, with the gap to the next one.
    cell: f32,
    /// How many are before the line.
    kept: usize,
    mouse: f32,
    /// How far the mouse pushes the ends of the dock away.
    push: f32,
    /// The size to load the pictures at.
    picture: f32,
}

impl Shelf {
    fn cell(&self, index: usize) -> Rect {
        let line = if index < self.kept { 0.0 } else { LINE };
        let start = index as f32 * self.cell + line + EDGE - GAP / 2.0;
        if self.position.is_vertical() {
            let top = self.rect.top() + start;
            Rect::from_x_y_ranges(self.rect.x_range(), top..=top + self.cell)
        } else {
            let left = self.rect.left() + start;
            Rect::from_x_y_ranges(left..=left + self.cell, self.rect.y_range())
        }
    }

    /// As on the Mac, what is next to the mouse is larger, and the rest makes room for it. What is
    /// next to the mouse stays there.
    fn place(&self, at: f32) -> f32 {
        let away = (at - self.mouse) / (REACH * self.cell);
        at + self.push * (away.clamp(-1.0, 1.0) * FRAC_PI_2).sin()
    }

    fn origin(&self) -> f32 {
        if self.position.is_vertical() {
            self.rect.top()
        } else {
            self.rect.left()
        }
    }

    fn cell_start(&self, cell: Rect) -> f32 {
        if self.position.is_vertical() {
            cell.top()
        } else {
            cell.left()
        }
    }

    fn cell_end(&self, cell: Rect) -> f32 {
        if self.position.is_vertical() {
            cell.bottom()
        } else {
            cell.right()
        }
    }
}

/// An app that was started, but has no window yet.
struct Starting {
    app: String,
    since: f64,
    /// The newest window at that time.
    after: WindowId,
}

struct Item<'a> {
    /// See `Entries::app_of`.
    id: String,
    entry: Option<Arc<Entry>>,
    windows: Vec<&'a Window>,
}

impl Item<'_> {
    fn name(&self) -> String {
        if let Some(entry) = &self.entry {
            return entry.name.clone();
        }
        let title = self.windows.first().map(|it| it.title());
        title.filter(|it| !it.is_empty()).unwrap_or(self.id.clone())
    }

    fn icon(&self) -> &str {
        self.entry.as_ref().map_or(&self.id, |it| &it.icon)
    }
}

/// The side of its pictures.
fn picture(screen: &Screen) -> f32 {
    if screen.size().min_elem() < 600.0 {
        40.0
    } else {
        48.0
    }
}

/// Where the dock sits on `screen`: on the phone's own screen in portrait mode it stays at the
/// bottom unless `dock_in_portrait` is enabled.
pub fn position(screen: &Screen, settings: &Settings) -> DockPosition {
    let size = screen.size();
    if !settings.dock_in_portrait && screen.id == PHONE && size.y > size.x {
        DockPosition::Bottom
    } else {
        settings.dock_position
    }
}

/// Of the space it takes from the windows.
pub fn size(screen: &Screen, shared: &Shared) -> f32 {
    let cramped = match position(screen, &shared.settings) {
        DockPosition::Bottom => screen.size().y < 480.0,
        DockPosition::Left | DockPosition::Right => screen.size().x < 480.0,
    };
    if cramped || shared.settings.hide_dock {
        0.0
    } else {
        EDGE + picture(screen) + LOWER_EDGE + 2.0 * GAP
    }
}

impl Dock {
    /// Where a minimized window went.
    pub fn place(&self, server: &Server, window: &Window) -> Pos2 {
        let main = server.main_window(window.id);
        let mut places = self.places.iter();
        let place = places.find(|(screen, id, _)| (*screen, *id) == (window.screen, main));
        let screen = server.screen(window.screen);
        let rect = screen.rect();
        let fallback = match screen.dock_side {
            DockPosition::Bottom => rect.center_bottom(),
            DockPosition::Left => rect.left_center(),
            DockPosition::Right => rect.right_center(),
        };
        place.map_or(fallback, |(.., place)| *place)
    }

    /// This app will have a window soon. The newest one yet is `after`.
    pub fn starts(&mut self, app: String, since: f64, after: WindowId) {
        self.starting.retain(|it| it.app != app);
        self.starting.push(Starting { app, since, after });
    }

    /// It won't.
    pub fn stopped(&mut self, app: &str) {
        self.starting.retain(|it| it.app != app);
    }

    /// The apps the user keeps, and then the others in the order they were started.
    fn items<'a>(
        &mut self,
        ctx: &Context,
        server: &'a Server,
        shared: &mut Shared,
    ) -> Vec<Item<'a>> {
        let windows = server.main_windows();
        let entries = &mut shared.entries;
        let is_unknown = |it: &&&Window| entries.of_window(&it.app_id).is_none();
        let unknown = windows.iter().filter(is_unknown).count();
        if std::mem::replace(&mut self.unknown, unknown) < unknown {
            // Perhaps it was installed just now.
            entries.refresh(ctx);
        }

        let now = ctx.input(|it| it.time);
        self.starting.retain(|it| now - it.since < PATIENCE);

        let mut items: Vec<Item> = Vec::new();
        let starting = self.starting.iter().map(|it| &it.app);
        for id in shared.settings.pinned.iter().chain(starting) {
            if let Some(entry) = entries.get(id) {
                if !items.iter().any(|it| it.id == *id) {
                    items.push(Item {
                        id: id.clone(),
                        entry: Some(entry.clone()),
                        windows: Vec::new(),
                    });
                }
            }
        }
        for window in windows {
            let (id, entry) = entries.app_of(window);
            match items.iter_mut().find(|it| it.id == id) {
                Some(item) => item.windows.push(window),
                None => items.push(Item {
                    id,
                    entry: entry.cloned(),
                    windows: vec![window],
                }),
            }
        }
        self.starting.retain(|starting| {
            let mut items = items.iter().filter(|it| it.id == starting.app);
            !items.any(|it| it.windows.iter().any(|it| it.id > starting.after))
        });
        items
    }

    /// A picture whose place at rest starts at `start`. Returns its middle along the dock.
    fn picture(
        &self,
        ui: &mut Ui,
        shelf: &Shelf,
        response: &Response,
        start: f32,
        (id, icon, name): (&str, &str, &str),
    ) -> f32 {
        let (a, b) = (shelf.place(start), shelf.place(start + shelf.cell));
        let side = (b - a) * (1.0 - GAP / shelf.cell);
        let along = (a + b) / 2.0;
        let mut center = match shelf.position {
            DockPosition::Bottom => pos2(along, shelf.rect.bottom() - LOWER_EDGE - side / 2.0),
            DockPosition::Left => pos2(shelf.rect.left() + LOWER_EDGE + side / 2.0, along),
            DockPosition::Right => pos2(shelf.rect.right() - LOWER_EDGE - side / 2.0, along),
        };
        if let Some(starting) = self.starting.iter().find(|it| it.app == id) {
            let time = ui.input(|it| it.time) - starting.since;
            let bounce = 12.0 * (time * std::f64::consts::TAU / 1.4).sin().abs() as f32;
            match shelf.position {
                DockPosition::Bottom => center.y -= bounce,
                DockPosition::Left => center.x += bounce,
                DockPosition::Right => center.x -= bounce,
            }
            ui.ctx().request_repaint();
        }
        let pressed = response.is_pointer_button_down_on() && !response.dragged();
        let press = response.id.with("press");
        let pressed = ui.ctx().animate_bool_with_time(press, pressed, 0.08);
        // Loading it at each size on the way would take too long.
        let scale = side * (1.0 - 0.1 * pressed) / shelf.picture;
        let around = TSTransform::new(center.to_vec2() * (1.0 - scale), scale);
        let rect = Rect::from_center_size(center, Vec2::splat(shelf.picture));
        ui.with_visual_transform(around, |ui| {
            pictures::paint(ui.painter(), &[icon], name, rect);
        });
        along
    }
}

impl Shell {
    pub(super) fn docks(&mut self, ctx: &Context, server: &Server) {
        let items = self.dock.items(ctx, server, &mut self.shared);
        for screen in &server.screens {
            if server.is_fullscreen(screen.id) {
                self.dock.called.take_if(|it| *it == screen.id);
            } else {
                self.dock(ctx, server, screen, &items);
            }
        }
    }

    fn dock(&mut self, ctx: &Context, server: &Server, on: &Screen, items: &[Item]) {
        let screen = on.rect();
        let id = Id::unique(("dock", on.id));
        let position = position(on, &self.shared.settings);
        // With the button for all apps.
        let count = items.len() + 1;
        let is_kept = |it: &&Item| self.shared.settings.pinned.contains(&it.id);
        let kept = 1 + items.iter().filter(is_kept).count();
        let line = if kept < count { LINE } else { 0.0 };
        let ends = 2.0 * EDGE - GAP + line;
        let room = if position.is_vertical() {
            (screen.height() - on.panel - 2.0 * GAP).max(0.0)
        } else {
            screen.width() - 2.0 * GAP
        };
        let cell = ((room - ends) / count as f32).min(picture(on) + GAP);
        let side = cell - GAP;
        let length =
            ctx.animate_value_with_time(id.with("length"), count as f32 * cell + ends, ANIMATION);
        let thickness = EDGE + side + LOWER_EDGE;
        let (size, corner) = match position {
            DockPosition::Bottom => {
                let size = vec2(length, thickness);
                let corner = screen.center_bottom() - vec2(size.x / 2.0, GAP + size.y);
                (size, corner)
            }
            DockPosition::Left => {
                let size = vec2(thickness, length);
                let center_y = (screen.top() + on.panel + screen.bottom()) / 2.0;
                let corner = pos2(screen.left() + GAP, center_y - size.y / 2.0);
                (size, corner)
            }
            DockPosition::Right => {
                let size = vec2(thickness, length);
                let center_y = (screen.top() + on.panel + screen.bottom()) / 2.0;
                let corner = pos2(screen.right() - GAP - size.x, center_y - size.y / 2.0);
                (size, corner)
            }
        };
        let dock = on.snap_rect(Rect::from_min_size(corner, size));
        let extend_to_edge = |rect: Rect| match position {
            DockPosition::Bottom => rect.with_max_y(screen.bottom()),
            DockPosition::Left => rect.with_min_x(screen.left()),
            DockPosition::Right => rect.with_max_x(screen.right()),
        };
        let to_edge = extend_to_edge(dock);

        // It gets out of the way of windows that need its place.
        let covered = on.dock == 0.0
            && !self.switcher.open
            && server
                .shown_windows()
                .any(|it| it.rest_rect(server).intersects(dock));
        let pointer = server.seat.pointer;
        let has_menu = Popup::is_any_open(ctx);
        let index = server.screens.iter().position(|it| it.id == on.id);
        let inner_edge = match position {
            DockPosition::Bottom => false,
            DockPosition::Left => index.is_some_and(|i| i > 0),
            DockPosition::Right => index.is_some_and(|i| i + 1 < server.screens.len()),
        };
        let called = self.dock.called == Some(on.id);
        let near = if called && !inner_edge {
            to_edge.contains(pointer) || has_menu
        } else {
            let at_edge = !inner_edge
                && match position {
                    DockPosition::Bottom => pointer.y >= screen.bottom() - 2.0,
                    DockPosition::Left => {
                        pointer.x <= screen.left() + 2.0 && pointer.y >= screen.top() + on.panel
                    }
                    DockPosition::Right => {
                        pointer.x >= screen.right() - 2.0 && pointer.y >= screen.top() + on.panel
                    }
                };
            at_edge && server.pointer_screen().id == on.id && server.grab.is_none()
        };
        if called || near {
            self.dock.called = (covered && near).then_some(on.id);
        }
        let shown = ctx.animate_bool_with_time(id, !covered || near, ANIMATION);
        if shown == 0.0 {
            return;
        }

        let holds = server.grab.is_some() || ctx.dragged_id().is_some();
        let over = self.has_mouse && to_edge.contains(pointer) && !holds && !has_menu;
        if over {
            self.dock.mouse = if position.is_vertical() {
                pointer.y
            } else {
                pointer.x
            };
        }
        let swell = id.with("swell");
        let easing = easing::cubic_out;
        let part = ctx.animate_bool_with_time_and_easing(swell, over, ANIMATION, easing);
        let push = SWELL * REACH * cell * FRAC_2_PI * part;
        let used = if position.is_vertical() {
            dock.height()
        } else {
            dock.width()
        };
        let push = push.min((room - used) / 2.0).max(0.0);
        let slide = match position {
            DockPosition::Bottom => vec2(0.0, (1.0 - shown) * (size.y + 2.0 * GAP)),
            DockPosition::Left => vec2(-(1.0 - shown) * (size.x + 2.0 * GAP), 0.0),
            DockPosition::Right => vec2((1.0 - shown) * (size.x + 2.0 * GAP), 0.0),
        };
        let shelf = Shelf {
            rect: dock.translate(slide),
            position,
            cell,
            kept,
            mouse: self.dock.mouse,
            push,
            picture: if push > 0.0 {
                side * (1.0 + SWELL)
            } else {
                side
            },
        };
        let rect = shelf.rect;
        let rect = if position.is_vertical() {
            let ends = shelf.place(rect.top())..=shelf.place(rect.bottom());
            Rect::from_x_y_ranges(rect.x_range(), ends)
        } else {
            let ends = shelf.place(rect.left())..=shelf.place(rect.right());
            Rect::from_x_y_ranges(ends, rect.y_range())
        };
        Area::new(id)
            .order(Order::Foreground)
            .default_size(rect.size())
            .fixed_pos(rect.min)
            .constrain_to(screen)
            .constrain(false)
            .show(ctx, |ui| {
                ui.allocate_rect(extend_to_edge(rect), Sense::click());
                // The wallpaper behind milky glass, even if there is a window.
                let painter = ui.painter();
                let corner = EDGE + side / 4.0;
                painter.add(theme::SHADOW.as_shape(rect, corner));
                let part = |at: Pos2| ((at - screen.min) / screen.size()).to_pos2();
                let part = Rect::from_min_max(part(rect.min), part(rect.max));
                let glass = RectShape::filled(rect, corner, theme::LIGHT);
                painter.add(glass.with_texture(ground::glow(ctx).id(), part));
                let accent = theme::palette(ui.visuals()).accent;
                let milk = theme::LIGHT.lerp_to_gamma(accent, 0.2);
                let milk = milk.gamma_multiply(if ui.visuals().dark_mode { 0.12 } else { 0.22 });
                let line = Stroke::new(1.0, theme::LIGHT.gamma_multiply(0.25));
                painter.rect(rect, corner, milk, line, StrokeKind::Inside);
                if kept < count {
                    if position.is_vertical() {
                        let y = shelf.place(shelf.cell(kept).top() - LINE / 2.0);
                        let x = rect.shrink2(vec2(14.0, 0.0)).x_range();
                        painter.hline(x, on.snap(pos2(0.0, y)).y, line);
                    } else {
                        let x = shelf.place(shelf.cell(kept).left() - LINE / 2.0);
                        let y = rect.shrink2(vec2(0.0, 14.0)).y_range();
                        painter.vline(on.snap(pos2(x, 0.0)).x, y, line);
                    }
                }
                self.dock_apps(ui, server, on, items, &shelf);
            });
    }

    fn dock_apps(
        &mut self,
        ui: &mut Ui,
        server: &Server,
        screen: &Screen,
        items: &[Item],
        shelf: &Shelf,
    ) {
        let position = shelf.position;
        let names = !Popup::is_any_open(ui.ctx()) && self.has_mouse;
        let cell = shelf.cell(0);
        let response = ui.interact(cell, ui.scope_id().with("applications"), Sense::click());
        let picture = ("", "applications", "Applications");
        let along = self
            .dock
            .picture(ui, shelf, &response, shelf.cell_start(cell), picture);
        if response.clicked() {
            self.launcher.open = !self.launcher.open;
        }
        let mut hint = (names && response.hovered()).then(|| (along, "Applications".into()));

        let shared = &mut self.shared;
        self.dock.places.retain(|it| it.0 != screen.id);
        let focus = server.focus.map(|it| server.main_window(it));
        // From where the pointer moved away while it is pressed.
        let (from, at) = ui.input(|it| (it.pointer.press_origin(), it.pointer.latest_pos()));
        let moved = from.filter(|from| at.is_some_and(|at| from.distance(at) > SLOP));
        for (index, item) in items.iter().enumerate() {
            let id = ui.scope_id().with(&item.id);
            let cell = shelf.cell(index + 1);
            // Only an app we know can be kept.
            let sense = match item.entry {
                Some(_) => Sense::click_and_drag(),
                None => Sense::click(),
            };
            let response = ui.interact(cell, id, sense);
            // A finger that was held opened the menu, and carries the app if it moves on.
            let menu = Popup::default_response_id(&response);
            let carries = item.entry.is_some()
                && moved.is_some_and(|from| cell.contains(from))
                && Popup::is_id_open(ui.ctx(), menu);
            if carries {
                Popup::close_all(ui.ctx());
                ui.ctx().set_dragged_id(id);
            }
            let (mut cell_pos, mut time) = (shelf.cell_start(cell), ANIMATION);
            // The last movement can come together with the release.
            let dragged = response.dragged() || response.drag_stopped();
            if let (true, Some(at)) = (dragged, response.interact_pointer_pos()) {
                let at_along = if position.is_vertical() { at.y } else { at.x };
                // One that isn't kept yet is, once it is before the line.
                let kept = shelf.kept - 1;
                let passed = (1..=kept).filter(|it| shelf.cell_end(shelf.cell(*it)) < at_along);
                let last = if index < kept { kept - 1 } else { kept };
                let to = passed.count().min(last);
                if to != index && to < kept {
                    let pinned = &mut shared.settings.pinned;
                    pinned.retain(|it| *it != item.id);
                    let next = items.get(to).map(|it| &it.id);
                    let place = pinned.iter().position(|it| Some(it) == next);
                    let place = place.map_or(pinned.len(), |it| it + usize::from(to > index));
                    pinned.insert(place, item.id.clone());
                }
                (cell_pos, time) = (at_along - shelf.cell / 2.0, 0.0);
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
            let origin = shelf.origin();
            let cell_pos = origin
                + ui.ctx()
                    .animate_value_with_time(id, cell_pos - origin, time);
            let name = item.name();
            let picture = (&*item.id, item.icon(), &*name);
            let along = self.dock.picture(ui, shelf, &response, cell_pos, picture);
            let place = if position.is_vertical() {
                pos2(cell.center().x, along)
            } else {
                pos2(along, cell.center().y)
            };
            let places = item.windows.iter().map(|it| (screen.id, it.id, place));
            self.dock.places.extend(places);
            let focused = item.windows.iter().any(|it| Some(it.id) == focus);
            if !item.windows.is_empty() {
                let long = ui.ctx().animate_bool(id.with("focused"), focused);
                let span = lerp(4.0..=14.0, long);
                let (size, corner) = match position {
                    DockPosition::Bottom => (
                        vec2(span, 4.0),
                        pos2(along - span / 2.0, cell.bottom() - 6.5),
                    ),
                    DockPosition::Left => {
                        (vec2(4.0, span), pos2(cell.left() + 2.5, along - span / 2.0))
                    }
                    DockPosition::Right => (
                        vec2(4.0, span),
                        pos2(cell.right() - 6.5, along - span / 2.0),
                    ),
                };
                let mark = Rect::from_min_size(screen.snap(corner), size);
                ui.painter().rect_filled(mark, 2.0, theme::LIGHT);
            }
            if names && response.hovered() {
                hint = Some((along, name));
            }

            let mut opens = response.secondary_clicked();
            if response.clicked() && !response.double_clicked() {
                self.launcher.open = false;
                match (&item.windows[..], &item.entry) {
                    ([], Some(entry)) => shared.actions.push(entry.start(None)),
                    ([window], _) if focused => shared.actions.push(Action::Minimize(window.id)),
                    ([window], _) => shared.actions.push(Action::Raise(window.id)),
                    _ => opens = true,
                }
            }
            if let (true, Some(entry)) = (response.middle_clicked(), &item.entry) {
                shared.actions.push(entry.start_window());
            }
            let (align, alternatives) = match position {
                DockPosition::Bottom => {
                    (RectAlign::TOP, [RectAlign::TOP_START, RectAlign::TOP_END])
                }
                DockPosition::Left => (
                    RectAlign::RIGHT,
                    [RectAlign::RIGHT_START, RectAlign::RIGHT_END],
                ),
                DockPosition::Right => (
                    RectAlign::LEFT,
                    [RectAlign::LEFT_START, RectAlign::LEFT_END],
                ),
            };
            Popup::menu(&response)
                .open_memory(opens.then_some(SetOpenCommand::Toggle))
                .align(align)
                .align_alternatives(&alternatives)
                .gap(GAP)
                .show(|ui| {
                    if item.windows.len() > 1 {
                        ui.spacing_mut().indent = theme::SYMBOL_INDENT;
                        window_list(ui, &item.windows, focus, &mut shared.actions);
                        widgets::menu_gap(ui);
                    }
                    app_menu(ui, item.entry.as_deref(), &item.windows, shared);
                });
        }
        if let Some((along, name)) = hint {
            let at = match position {
                DockPosition::Bottom => pos2(
                    along,
                    shelf.rect.bottom() - LOWER_EDGE - shelf.picture - theme::GAP,
                ),
                DockPosition::Left => pos2(
                    shelf.rect.left() + LOWER_EDGE + shelf.picture + theme::GAP,
                    along,
                ),
                DockPosition::Right => pos2(
                    shelf.rect.right() - LOWER_EDGE - shelf.picture - theme::GAP,
                    along,
                ),
            };
            let within = screen.rect();
            let within = within.with_min_y(within.top() + screen.panel);
            hint_at(ui, within, at, position, name);
        }
    }
}

/// The name of an app, next to `at`.
fn hint_at(ui: &Ui, screen: Rect, at: Pos2, position: DockPosition, name: String) {
    let text = widgets::line(ui, name, theme::font(), theme::LIGHT, 320.0);
    let size = text.size() + vec2(20.0, 8.0);
    let min = match position {
        DockPosition::Bottom => {
            let end = screen.right() - GAP - size.x;
            let left = (at.x - size.x / 2.0).min(end).max(screen.left() + GAP);
            pos2(left, at.y - size.y)
        }
        DockPosition::Left => {
            let end = screen.bottom() - GAP - size.y;
            let top = (at.y - size.y / 2.0).min(end).max(screen.top() + GAP);
            pos2(at.x, top)
        }
        DockPosition::Right => {
            let end = screen.bottom() - GAP - size.y;
            let top = (at.y - size.y / 2.0).min(end).max(screen.top() + GAP);
            pos2(at.x - size.x, top)
        }
    };
    let rect = Rect::from_min_size(min, size);
    let line = Stroke::new(1.0, theme::LIGHT.gamma_multiply(0.12));
    let fill = theme::PANEL.gamma_multiply(0.94);
    let corner = theme::SMALL_CORNER;
    ui.painter()
        .rect(rect, corner, fill, line, StrokeKind::Inside);
    ui.painter()
        .galley(rect.min + vec2(10.0, 4.0), text, theme::LIGHT);
}
