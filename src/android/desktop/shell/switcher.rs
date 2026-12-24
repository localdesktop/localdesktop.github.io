//! All open windows side by side, and Alt+Tab.

use std::time::{Duration, Instant};

use egui::{
    emath::{easing, TSTransform},
    pos2, vec2, Align2, Area, Context, Id, Key, Order, Rect, Sense, Shape, Stroke, StrokeKind, Ui,
    Vec2,
};

use super::{
    frame::glide,
    spaces::{self, Slides},
    theme, widgets, Action, Shared,
};
use crate::android::desktop::{
    entries::Entries,
    server::{Screen, Server},
    windows::{Window, WindowId, NARROW},
};

/// Seconds for all windows to move to their places.
const ANIMATION: f32 = 0.18;
const GAP: f32 = 28.0;
/// The height of the title below a window.
const LABEL: f32 = 36.0;
/// Windows aren't shown larger than this, even if there is just one.
const LARGEST: f32 = 0.8;
/// Someone who presses Alt+Tab only briefly doesn't want to see the panel.
const PATIENCE: Duration = Duration::from_millis(140);
/// A window that is quickly pushed up closes, in seconds and points.
const FLICK: (f64, f32) = (0.35, 80.0);
/// An app in the panel of Alt+Tab.
const TILE: f32 = 92.0;

#[derive(Default)]
pub struct Switcher {
    pub open: bool,
    /// How far the windows are on the way to their places, from 0 to 1.
    pub part: f32,
    places: Vec<(WindowId, Rect)>,
    /// The one the arrow keys or the pointer went to.
    chosen: Option<WindowId>,
    pushed: Option<Pushed>,
    recent: Option<Recent>,
}

/// The window that is dragged out of its place.
struct Pushed {
    window: WindowId,
    by: Vec2,
    since: f64,
}

/// While Alt is held after Alt+Tab.
struct Recent {
    windows: Vec<WindowId>,
    chosen: usize,
    since: Instant,
}

impl Switcher {
    /// Whether it needs the keys.
    pub fn takes_keys(&self) -> bool {
        self.open || self.recent.is_some()
    }

    /// Find a place for each window. Comes before the windows are drawn.
    pub fn arrange(&mut self, ctx: &Context, server: &Server, slides: &Slides) {
        let part = ctx.animate_bool_with_time(Id::unique("overview"), self.open, ANIMATION);
        self.part = easing::cubic_out(part);
        if !self.open {
            (self.chosen, self.pushed) = (None, None);
        }
        if part == 0.0 {
            return self.places.clear();
        }
        let last = std::mem::take(&mut self.places);
        let windows = server.main_windows();
        let mut desktops: Vec<_> = windows.iter().map(|it| it.desktop()).collect();
        desktops.sort_unstable();
        desktops.dedup();
        for desktop in desktops {
            if slides.aside(desktop).is_none() {
                continue;
            }
            let windows = windows.iter().filter(|it| it.desktop() == desktop);
            let sizes = windows.clone().map(|it| family_rect(server, it.id).size());
            let area = spaces::below(server.screen(desktop.0));
            let places = grid(area, &sizes.collect::<Vec<_>>());
            self.places
                .extend(windows.zip(places).map(|(window, place)| {
                    let was_there = last.iter().any(|it| it.0 == window.id);
                    let seconds = if was_there { ANIMATION } else { 0.0 };
                    let place = glide(ctx, Id::unique(("place", window.id)), place, seconds);
                    (window.id, place)
                }));
        }
    }

    /// How far this window or the one of its dialog is pushed out of its place.
    pub fn pushed(&self, server: &Server, window: WindowId) -> Option<Vec2> {
        let pushed = self.pushed.as_ref()?;
        (pushed.window == server.main_window(window)).then_some(pushed.by)
    }

    /// From where the window is on the desktop to its place among all windows.
    pub fn moves(&self, server: &Server, window: WindowId) -> Option<TSTransform> {
        let main = server.main_window(window);
        let (_, place) = self.places.iter().find(|(id, _)| *id == main)?;
        let frame = family_rect(server, main);
        let scale = place.width() / frame.width();
        let to = place.min.to_vec2() - frame.min.to_vec2() * scale;
        let moves = TSTransform::new(to, scale);
        let Some(by) = self.pushed(server, main) else {
            return Some(moves);
        };
        // On the way up it gets as small as in the pictures there, to not cover them.
        let (at, screen) = (server.seat.pointer, server.pointer_screen());
        let from = at - by;
        let way = by.y / (spaces::below(screen).top() - from.y);
        let small = spaces::height(screen) / place.height();
        let small = egui::lerp(1.0..=small, way.clamp(0.0, 1.0));
        let to = at.to_vec2() - from.to_vec2() * small;
        Some(TSTransform::new(to, small) * moves)
    }

    pub fn show(&mut self, ctx: &Context, server: &Server, shared: &mut Shared) {
        self.show_recent(ctx, server, shared);
        if self.part == 0.0 {
            return;
        }
        if self.open {
            self.read_keys(ctx, server, shared);
        }
        for screen in &server.screens {
            self.show_on(ctx, server, screen, shared);
        }
    }

    fn show_on(&mut self, ctx: &Context, server: &Server, screen: &Screen, shared: &mut Shared) {
        let area = screen.work_area();
        let here = (screen.id, screen.space);
        let windows = self.places.iter().filter_map(|(id, place)| {
            let window = server.find(*id).filter(|it| it.desktop() == here)?;
            Some((window, *place))
        });
        let windows: Vec<_> = windows.collect();
        Area::new(Id::unique(("overview", screen.id)))
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .constrain_to(screen.rect())
            .constrain(false)
            .interactable(self.open)
            .fade_in(false)
            .show(ctx, |ui| {
                ui.set_opacity(self.part);
                if ui.allocate_rect(area, Sense::click()).clicked() {
                    self.open = false;
                }
                if windows.is_empty() {
                    let color = theme::LIGHT;
                    let font = theme::font();
                    let center = spaces::below(screen).center();
                    ui.painter().text(
                        center,
                        Align2::CENTER_CENTER,
                        "No open windows",
                        font,
                        color,
                    );
                }
                for (window, place) in windows {
                    self.window(ui, server, shared, window, place);
                }
                self.spaces(ui, server, screen, shared, self.pushed.is_some());
            });
    }

    /// What is around the picture of a window.
    fn window(
        &mut self,
        ui: &mut Ui,
        server: &Server,
        shared: &mut Shared,
        window: &Window,
        place: Rect,
    ) {
        let id = window.id;
        let widget = Id::unique(("overview", id));
        let response = ui.interact(place, widget, Sense::click_and_drag());
        let button = Rect::from_center_size(place.right_top(), Vec2::splat(40.0));
        let close = ui.interact(button, widget.with("close"), Sense::click());
        if response.clicked() {
            shared.actions.push(Action::Raise(id));
            self.open = false;
        }
        let now = ui.input(|it| it.time);
        if response.dragged() {
            let pushed = self.pushed.get_or_insert(Pushed {
                window: id,
                by: Vec2::ZERO,
                since: now,
            });
            pushed.by += response.drag_delta();
        }
        let pushed = self.pushed.take_if(|_| response.drag_stopped());
        let to = spaces::target(server);
        let moves = pushed.is_some() && to != window.desktop();
        if moves {
            shared.actions.push(Action::MoveTo(id, to));
        }
        let (time, way) = FLICK;
        let gone = pushed.is_some_and(|it| !moves && now - it.since < time && it.by.y < -way);
        if gone || close.clicked() || response.middle_clicked() {
            shared.actions.push(Action::Close(id));
        }

        if self.pushed.is_some() {
            return;
        }
        if response.hovered() && ui.input(|it| it.pointer.is_moving()) {
            self.chosen = Some(id);
        }
        if self.chosen == Some(id) {
            let line = Stroke::new(3.0, theme::LIGHT);
            let around = place.expand(5.0);
            let corner = theme::CORNER + 2;
            ui.painter()
                .rect_stroke(around, corner, line, StrokeKind::Inside);
        }
        spaces::close_button(ui, &close, 14.0);

        let color = theme::LIGHT;
        let room = place.width().max(120.0) - 24.0;
        let title = widgets::line(ui, window.title(), theme::bold_font(), color, room);
        let left = place.center().x - (title.size().x + 24.0) / 2.0;
        let middle = place.bottom() + 5.0 + LABEL / 2.0;
        let icon = Rect::from_center_size(pos2(left + 9.0, middle), Vec2::splat(18.0));
        widgets::window_icon(ui, shared, window, icon);
        let at = pos2(left + 24.0, middle - title.size().y / 2.0);
        ui.painter().galley(at, title, color);
    }

    fn read_keys(&mut self, ctx: &Context, server: &Server, shared: &mut Shared) {
        let pressed = |key: Key| ctx.input(|it| it.key_pressed(key));
        if pressed(Key::Escape) {
            self.open = false;
        }
        if pressed(Key::Enter) {
            if let Some(id) = self.chosen {
                shared.actions.push(Action::Raise(id));
            }
            self.open = false;
        }
        let steps = [
            (Key::ArrowLeft, vec2(-1.0, 0.0)),
            (Key::ArrowRight, vec2(1.0, 0.0)),
            (Key::ArrowUp, vec2(0.0, -1.0)),
            (Key::ArrowDown, vec2(0.0, 1.0)),
        ];
        for (_, step) in steps.into_iter().filter(|(key, _)| pressed(*key)) {
            let now = self
                .chosen
                .or(server.focus.map(|it| server.main_window(it)));
            let now = self.places.iter().find(|(id, _)| Some(*id) == now);
            let Some((now, from)) = now.or(self.places.first()) else {
                return;
            };
            // The next one in that direction, better a bit further than off to the side.
            let way = |place: &Rect| {
                let by = place.center() - from.center();
                let along = by.dot(step);
                (along > 1.0).then_some(along + 3.0 * by.dot(step.rot90()).abs())
            };
            let ways = self.places.iter();
            let ways = ways.filter_map(|(id, place)| Some((id, way(place)?)));
            let next = ways.min_by(|a, b| a.1.total_cmp(&b.1));
            self.chosen = Some(*next.map_or(now, |(id, _)| id));
        }
    }

    /// Alt+Tab, or the same among the windows of the app in front.
    pub fn step(&mut self, server: &Server, entries: &Entries, in_app: bool, back: bool) {
        self.open = false;
        let first = self.recent.is_none();
        let recent = self.recent.get_or_insert_with(|| {
            let app = |it: &Window| entries.app_of(it).0;
            let same = server.focused_window().filter(|_| in_app).map(app);
            let windows = server.windows.iter().rev().filter(|it| server.is_main(it));
            let windows = windows.filter(|it| same.is_none() || same == Some(app(it)));
            Recent {
                windows: windows.map(|it| it.id).collect(),
                chosen: 0,
                since: Instant::now(),
            }
        });
        let count = recent.windows.len();
        // The first step leads away from the window with the focus.
        if count > 0 && !(first && server.focus.is_none()) {
            recent.chosen = (recent.chosen + if back { count - 1 } else { 1 }) % count;
        }
    }

    /// Alt was released, or Escape pressed. Returns the window that was chosen.
    pub fn finish(&mut self) -> Option<WindowId> {
        let recent = self.recent.take()?;
        recent.windows.get(recent.chosen).copied()
    }

    /// The panel of Alt+Tab.
    fn show_recent(&mut self, ctx: &Context, server: &Server, shared: &mut Shared) {
        let Some(recent) = &mut self.recent else {
            return;
        };
        let find = |id: &WindowId| server.find(*id);
        // Some may have closed since.
        let before = recent.windows[..recent.chosen].iter().filter_map(find);
        recent.chosen = before.count();
        recent.windows.retain(|it| find(it).is_some());
        recent.chosen = recent.chosen.min(recent.windows.len().saturating_sub(1));
        if let Some(wait) = PATIENCE.checked_sub(recent.since.elapsed()) {
            return ctx.request_repaint_after(wait);
        }
        let windows: Vec<_> = recent.windows.iter().filter_map(find).collect();
        if windows.is_empty() {
            return;
        }
        let on = server.pointer_screen();
        let screen = on.rect();
        let columns = ((screen.width() - 48.0) / TILE) as usize;
        let columns = windows.len().min(columns.max(1));
        let rows = windows.len().div_ceil(columns);
        let size = vec2(columns as f32, rows as f32) * TILE;
        let around = vec2(size.x.max(240.0) + 24.0, size.y + 24.0 + LABEL);
        let panel = Rect::from_center_size(screen.center(), around);
        let panel = Rect::from_min_size(on.snap(panel.min), panel.size());
        let first = panel.center_top() + vec2(-size.x / 2.0, 12.0);
        let mut clicked = None;
        Area::new(Id::unique("recent windows"))
            .order(Order::Foreground)
            .fixed_pos(panel.min)
            .constrain_to(screen)
            .fade_in(false)
            .show(ctx, |ui| {
                ui.allocate_rect(panel, Sense::hover());
                let shadow = theme::SHADOW.as_shape(panel, theme::CORNER);
                ui.painter().add(Shape::from(shadow));
                let line = Stroke::new(1.0, theme::LIGHT.gamma_multiply(0.15));
                ui.painter()
                    .rect(panel, theme::CORNER, theme::PANEL, line, StrokeKind::Inside);
                for (index, window) in windows.iter().enumerate() {
                    let cell = vec2((index % columns) as f32, (index / columns) as f32);
                    let tile = Rect::from_min_size(first + cell * TILE, Vec2::splat(TILE));
                    let tile = tile.shrink(4.0);
                    let widget = Id::unique(("recent window", window.id));
                    let response = ui.interact(tile, widget, Sense::click());
                    if response.clicked() {
                        clicked = Some(window.id);
                    }
                    let chosen = index == recent.chosen;
                    widgets::ground(ui, &response, tile, theme::LIGHT, chosen);
                    let icon = Rect::from_center_size(tile.center(), Vec2::splat(48.0));
                    widgets::window_icon(ui, shared, window, icon);
                }
                if let Some(window) = windows.get(recent.chosen) {
                    let bottom = panel.bottom() - 8.0;
                    let room = panel.with_min_y(bottom - LABEL).with_max_y(bottom);
                    let room = room.shrink2(vec2(16.0, 0.0));
                    let (align, font) = (Align2::CENTER_CENTER, theme::bold_font());
                    widgets::text(ui, room, align, window.title(), font, theme::LIGHT);
                }
            });
        if let Some(id) = clicked {
            shared.actions.push(Action::Raise(id));
            self.recent = None;
        }
    }
}

/// Around a window and its dialogs.
fn family_rect(server: &Server, main: WindowId) -> Rect {
    let family = server
        .windows
        .iter()
        .filter(|it| it.mapped && server.main_window(it.id) == main);
    family.fold(Rect::NOTHING, |all, it| all.union(it.frame_rect(server)))
}

/// The places that show windows of these sizes as large as possible.
fn grid(area: Rect, sizes: &[Vec2]) -> Vec<Rect> {
    let gap = if area.width() < NARROW { 20.0 } else { GAP };
    let area = area.shrink(gap);
    let count = sizes.len();
    let shape = |columns: usize| {
        let cells = vec2(columns as f32, count.div_ceil(columns) as f32);
        let room = area.size() - (cells - Vec2::splat(1.0)) * gap - vec2(0.0, cells.y * LABEL);
        room / cells
    };
    let fit = |size: Vec2, cell: Vec2| (cell / size).min_elem().min(LARGEST);
    let total = |columns: &usize| {
        let cell = shape(*columns);
        sizes.iter().map(|size| fit(*size, cell)).sum::<f32>()
    };
    let best = (1..=count).max_by(|a, b| total(a).total_cmp(&total(b)));
    let columns = best.unwrap_or(1);
    let cell = shape(columns);
    let step = cell + vec2(gap, gap + LABEL);
    let places = sizes.iter().enumerate().map(|(index, size)| {
        let (row, column) = (index / columns, index % columns);
        // The last row can have fewer.
        let in_row = columns.min(count - row * columns);
        let left = area.center().x - (in_row as f32 * step.x - gap) / 2.0;
        let min = pos2(
            left + column as f32 * step.x,
            area.top() + row as f32 * step.y,
        );
        let center = Rect::from_min_size(min, cell).center();
        Rect::from_center_size(center, *size * fit(*size, cell))
    });
    places.collect()
}
