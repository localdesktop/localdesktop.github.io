//! The dock at the bottom of the screen: the apps the user keeps there, and those that are open.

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
    server::Server,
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

#[derive(Default)]
pub struct Dock {
    starting: Vec<Starting>,
    /// How many windows were of no app we know.
    unknown: usize,
    /// Where the apps of these windows are.
    places: Vec<(WindowId, Pos2)>,
    /// The pointer called it although windows cover its place.
    called: bool,
    /// Where the mouse was on it last.
    mouse: f32,
}

/// Where everything in the dock is.
struct Shelf {
    /// While the mouse is somewhere else.
    rect: Rect,
    /// The width of an app, with the gap to the next one.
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
        let left = self.rect.left() + EDGE - GAP / 2.0 + index as f32 * self.cell + line;
        Rect::from_x_y_ranges(left..=left + self.cell, self.rect.y_range())
    }

    /// As on the Mac, what is next to the mouse is larger, and the rest makes room for it. What is
    /// below the mouse stays there.
    fn place(&self, x: f32) -> f32 {
        let away = (x - self.mouse) / (REACH * self.cell);
        x + self.push * (away.clamp(-1.0, 1.0) * FRAC_PI_2).sin()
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
fn picture(server: &Server) -> f32 {
    let size = server.screen.size();
    if size.min_elem() < 600.0 {
        40.0
    } else {
        48.0
    }
}

/// Of the space it takes from the windows.
pub fn height(server: &Server, shared: &Shared) -> f32 {
    let cramped = server.screen.size().y < 480.0;
    if server.is_fullscreen() || cramped || shared.settings.hide_dock {
        0.0
    } else {
        EDGE + picture(server) + LOWER_EDGE + 2.0 * GAP
    }
}

impl Dock {
    /// Where a minimized window went.
    pub fn place(&self, server: &Server, window: WindowId) -> Pos2 {
        let window = server.main_window(window);
        let place = self.places.iter().find(|(id, _)| *id == window);
        place.map_or(server.screen.rect().center_bottom(), |(_, place)| *place)
    }

    /// This app will have a window soon. The newest one yet is `after`.
    pub fn starts(&mut self, app: String, since: f64, after: WindowId) {
        self.starting.retain(|it| it.app != app);
        self.starting.push(Starting { app, since, after });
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

    /// A picture whose place at rest starts at `left`. Returns its middle.
    fn picture(
        &self,
        ui: &mut Ui,
        shelf: &Shelf,
        response: &Response,
        left: f32,
        (id, icon, name): (&str, &str, &str),
    ) -> f32 {
        let (left, right) = (shelf.place(left), shelf.place(left + shelf.cell));
        let side = (right - left) * (1.0 - GAP / shelf.cell);
        let bottom = shelf.rect.bottom() - LOWER_EDGE;
        let mut center = pos2((left + right) / 2.0, bottom - side / 2.0);
        if let Some(starting) = self.starting.iter().find(|it| it.app == id) {
            let time = ui.input(|it| it.time) - starting.since;
            center.y -= 12.0 * (time * std::f64::consts::TAU / 1.4).sin().abs() as f32;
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
        center.x
    }
}

impl Shell {
    pub(super) fn dock(&mut self, ctx: &Context, server: &Server) {
        if server.is_fullscreen() {
            self.dock.called = false;
            return;
        }
        let items = self.dock.items(ctx, server, &mut self.shared);
        let screen = server.screen.rect();
        let id = Id::unique("dock");
        // With the button for all apps.
        let count = items.len() + 1;
        let is_kept = |it: &&Item| self.shared.settings.pinned.contains(&it.id);
        let kept = 1 + items.iter().filter(is_kept).count();
        let line = if kept < count { LINE } else { 0.0 };
        let ends = 2.0 * EDGE - GAP + line;
        let room = screen.width() - 2.0 * GAP;
        let cell = ((room - ends) / count as f32).min(picture(server) + GAP);
        let side = cell - GAP;
        let size = vec2(
            ctx.animate_value_with_time(id.with("width"), count as f32 * cell + ends, ANIMATION),
            EDGE + side + LOWER_EDGE,
        );
        let corner = screen.center_bottom() - vec2(size.x / 2.0, GAP + size.y);
        let dock = server.screen.snap_rect(Rect::from_min_size(corner, size));
        let to_edge = dock.with_max_y(screen.bottom());

        // It gets out of the way of windows that need its place.
        let covered = server.dock == 0.0
            && !self.switcher.open
            && server
                .shown_windows()
                .any(|it| it.rest_rect(server).intersects(dock));
        let pointer = server.seat.pointer;
        let has_menu = Popup::is_any_open(ctx);
        let near = if self.dock.called {
            to_edge.contains(pointer) || has_menu
        } else {
            pointer.y >= screen.bottom() - 2.0 && server.grab.is_none()
        };
        self.dock.called = covered && near;
        let shown = ctx.animate_bool_with_time(id, !covered || near, ANIMATION);
        if shown == 0.0 {
            return;
        }

        let holds = server.grab.is_some() || ctx.dragged_id().is_some();
        let over = self.has_mouse && to_edge.contains(pointer) && !holds && !has_menu;
        if over {
            self.dock.mouse = pointer.x;
        }
        let swell = id.with("swell");
        let easing = easing::cubic_out;
        let part = ctx.animate_bool_with_time_and_easing(swell, over, ANIMATION, easing);
        let push = SWELL * REACH * cell * FRAC_2_PI * part;
        let push = push.min((room - dock.width()) / 2.0).max(0.0);
        let shelf = Shelf {
            rect: dock.translate(vec2(0.0, (1.0 - shown) * (size.y + 2.0 * GAP))),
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
        let ends = shelf.place(rect.left())..=shelf.place(rect.right());
        let rect = Rect::from_x_y_ranges(ends, rect.y_range());
        Area::new(id)
            .order(Order::Foreground)
            .default_size(rect.size())
            .fixed_pos(rect.min)
            .constrain_to(ctx.viewport_rect())
            .constrain(false)
            .show(ctx, |ui| {
                ui.allocate_rect(rect.with_max_y(screen.bottom()), Sense::click());
                // The wallpaper behind milky glass, even if there is a window.
                let painter = ui.painter();
                let corner = EDGE + side / 4.0;
                painter.add(theme::SHADOW.as_shape(rect, corner));
                let part = |at: Pos2| (at.to_vec2() / screen.size()).to_pos2();
                let part = Rect::from_min_max(part(rect.min), part(rect.max));
                let glass = RectShape::filled(rect, corner, theme::LIGHT);
                painter.add(glass.with_texture(ground::glow(ctx).id(), part));
                let accent = theme::palette(ui.visuals()).accent;
                let milk = theme::LIGHT.lerp_to_gamma(accent, 0.2);
                let milk = milk.gamma_multiply(if ui.visuals().dark_mode { 0.12 } else { 0.22 });
                let line = Stroke::new(1.0, theme::LIGHT.gamma_multiply(0.25));
                painter.rect(rect, corner, milk, line, StrokeKind::Inside);
                if kept < count {
                    let x = shelf.place(shelf.cell(kept).left() - LINE / 2.0);
                    let y = rect.shrink2(vec2(0.0, 14.0)).y_range();
                    painter.vline(server.screen.snap(pos2(x, 0.0)).x, y, line);
                }
                self.dock_apps(ui, server, &items, &shelf);
            });
    }

    fn dock_apps(&mut self, ui: &mut Ui, server: &Server, items: &[Item], shelf: &Shelf) {
        let names = !Popup::is_any_open(ui.ctx()) && self.has_mouse;
        let cell = shelf.cell(0);
        let response = ui.interact(cell, ui.scope_id().with("applications"), Sense::click());
        let picture = ("", "applications", "Applications");
        let x = self
            .dock
            .picture(ui, shelf, &response, cell.left(), picture);
        if response.clicked() {
            self.launcher.open = !self.launcher.open;
        }
        let mut hint = (names && response.hovered()).then(|| (x, "Applications".into()));

        let shared = &mut self.shared;
        let focus = server.front_window().map(|it| it.id);
        self.dock.places.clear();
        for (index, item) in items.iter().enumerate() {
            let id = ui.scope_id().with(&item.id);
            let cell = shelf.cell(index + 1);
            let kept = index + 1 < shelf.kept;
            let sense = if kept {
                Sense::click_and_drag()
            } else {
                Sense::click()
            };
            let response = ui.interact(cell, id, sense);
            let (mut left, mut time) = (cell.left(), ANIMATION);
            // The last movement can come together with the release.
            let dragged = response.dragged() || response.drag_stopped();
            if let (true, Some(at)) = (dragged, response.interact_pointer_pos()) {
                reorder(shared, items, index, at.x - cell.center().x, shelf.cell);
                (left, time) = (at.x - shelf.cell / 2.0, 0.0);
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
            let start = shelf.rect.left();
            let left = start + ui.ctx().animate_value_with_time(id, left - start, time);
            let name = item.name();
            let picture = (&*item.id, item.icon(), &*name);
            let x = self.dock.picture(ui, shelf, &response, left, picture);
            let place = pos2(x, cell.center().y);
            let places = item.windows.iter().map(|it| (it.id, place));
            self.dock.places.extend(places);
            let focused = item.windows.iter().any(|it| Some(it.id) == focus);
            if !item.windows.is_empty() {
                let long = ui.ctx().animate_bool(id.with("focused"), focused);
                let size = vec2(lerp(4.0..=14.0, long), 4.0);
                let corner = pos2(x - size.x / 2.0, cell.bottom() - 6.5);
                let mark = Rect::from_min_size(server.screen.snap(corner), size);
                ui.painter().rect_filled(mark, 2.0, theme::LIGHT);
            }
            if names && response.hovered() {
                hint = Some((x, name));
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
            Popup::menu(&response)
                .open_memory(opens.then_some(SetOpenCommand::Toggle))
                .align(RectAlign::TOP)
                .align_alternatives(&[RectAlign::TOP_START, RectAlign::TOP_END])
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
        if let Some((x, name)) = hint {
            let above = shelf.rect.bottom() - LOWER_EDGE - shelf.picture - theme::GAP;
            hint_at(ui, server.screen.rect(), pos2(x, above), name);
        }
    }
}

/// `by`: how far this app was dragged from its place.
fn reorder(shared: &mut Shared, items: &[Item], index: usize, by: f32, width: f32) {
    let next = match by {
        _ if by > width / 2.0 => index + 1,
        _ if by < -width / 2.0 && index > 0 => index - 1,
        _ => return,
    };
    let kept = &mut shared.settings.pinned;
    let place = |index: usize| {
        let id = &items.get(index)?.id;
        kept.iter().position(|it| it == id)
    };
    if let (Some(from), Some(to)) = (place(index), place(next)) {
        kept.swap(from, to);
    }
}

/// The name of an app, above `at`.
fn hint_at(ui: &Ui, screen: Rect, at: Pos2, name: String) {
    let text = widgets::line(ui, name, theme::font(), theme::LIGHT, 320.0);
    let size = text.size() + vec2(20.0, 8.0);
    let end = screen.right() - GAP - size.x;
    let left = (at.x - size.x / 2.0).min(end).max(GAP);
    let rect = Rect::from_min_size(pos2(left, at.y - size.y), size);
    let line = Stroke::new(1.0, theme::LIGHT.gamma_multiply(0.12));
    let fill = theme::PANEL.gamma_multiply(0.94);
    let corner = theme::SMALL_CORNER;
    ui.painter()
        .rect(rect, corner, fill, line, StrokeKind::Inside);
    ui.painter()
        .galley(rect.min + vec2(10.0, 4.0), text, theme::LIGHT);
}
