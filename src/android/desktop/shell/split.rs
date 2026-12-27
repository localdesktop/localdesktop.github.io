//! The edges between windows that are side by side, to drag.

use egui::{Area, Context, Id, Order, Rect, Sense, Vec2};

use super::{frame, theme, Action, Shell};
use crate::android::desktop::{
    server::{Screen, Server, PHONE},
    windows::{Edges, WindowId},
    REACH, TOUCH_REACH,
};

/// How far from it a mouse can grab an edge: closer than elsewhere, as apps are on both sides.
const MOUSE_REACH: f32 = 4.0;

impl Shell {
    pub(super) fn splits(&mut self, ctx: &Context, server: &Server) {
        // The phone's screen is a trackpad if it isn't one of them.
        let has_pad = self.shared.settings.trackpad || server.screens[0].id != PHONE;
        let has_mouse = self.has_mouse || has_pad;
        let reach = if has_mouse { MOUSE_REACH } else { TOUCH_REACH };
        for screen in &server.screens {
            let is_moving = self.slides.aside((screen.id, screen.space)) != Some(0.0);
            let has_dock = self.dock.called == Some(screen.id);
            if self.covers_windows() || self.shows_all_windows() || is_moving || has_dock {
                continue;
            }
            for (index, (line, window)) in lines(server, screen).into_iter().enumerate() {
                // It doesn't matter on which side of the window it is.
                let x = line.width() < line.height();
                let edges = Edges {
                    left: x,
                    top: !x,
                    right: x,
                    bottom: !x,
                };
                let rect = line.expand2(match x {
                    true => Vec2::new(reach, 0.0),
                    false => Vec2::new(0.0, reach),
                });
                let area = Area::new(Id::unique(("split", screen.id, index)));
                let area = area.order(Order::Foreground).default_size(rect.size());
                let area = area.constrain_to(screen.rect()).constrain(false);
                area.fixed_pos(rect.min).fade_in(false).show(ctx, |ui| {
                    let response = ui.allocate_rect(rect, Sense::click_and_drag());
                    let held = response.is_pointer_button_down_on();
                    if response.hovered() || held {
                        ctx.set_cursor_icon(frame::cursor(edges));
                        let accent = theme::palette(ui.visuals()).accent;
                        ui.painter().rect_filled(line.expand(1.0), 0.0, accent);
                    }
                    if held && ui.input(|it| it.pointer.primary_pressed()) {
                        self.shared.actions.push(Action::Resize(window, edges));
                    }
                    if response.double_clicked() {
                        self.shared.actions.push(Action::Center(window, edges));
                    }
                });
            }
        }
    }
}

/// Where nothing covers the edges between windows, and one of those.
fn lines(server: &Server, screen: &Screen) -> Vec<(Rect, WindowId)> {
    let mut lines: Vec<(Rect, WindowId)> = Vec::new();
    let mut above: Vec<Rect> = Vec::new();
    for window in server.shown_windows().rev() {
        if window.screen != screen.id {
            continue;
        }
        let popups = server.popups_of(window.id);
        above.extend(popups.map(|(popup, place)| place * server.geometry(popup)));
        let frame = window.frame_rect(server);
        let inner = server.inner_edges(window);
        let sides = [
            (inner.left, frame.with_max_x(frame.left())),
            (inner.right, frame.with_min_x(frame.right())),
            (inner.top, frame.with_max_y(frame.top())),
            (inner.bottom, frame.with_min_y(frame.bottom())),
        ];
        for (_, line) in sides.into_iter().filter(|it| it.0) {
            for line in free(line, &above) {
                // The window on the other side has the same.
                let same = lines.iter_mut().find(|it| {
                    let along = it.0.width() > 0.0;
                    along == (line.width() > 0.0) && it.0.intersects(line)
                });
                match same {
                    Some(same) => same.0 = same.0.union(line),
                    None => lines.push((line, window.id)),
                }
            }
        }
        above.push(match window.placement.is_part() {
            true => frame.shrink(1.0),
            // Its own edges can be grabbed too.
            false => frame.expand(REACH),
        });
    }
    lines
}

/// The parts of a line that none of these cover.
fn free(line: Rect, above: &[Rect]) -> Vec<Rect> {
    let mut parts = vec![line];
    for cover in above {
        let split = |part: Rect| {
            if !cover.intersects(part) {
                return [part, Rect::NOTHING];
            }
            match line.width() > 0.0 {
                true => [
                    part.with_max_x(cover.left()),
                    part.with_min_x(cover.right()),
                ],
                false => [
                    part.with_max_y(cover.top()),
                    part.with_min_y(cover.bottom()),
                ],
            }
        };
        parts = parts.into_iter().flat_map(split).collect();
        parts.retain(|it| it.size().max_elem() > 1.0);
    }
    parts
}
