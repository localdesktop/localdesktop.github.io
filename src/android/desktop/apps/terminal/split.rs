//! Several terminals next to each other, in one tab.

use std::os::fd::RawFd;

use egui::{vec2, CursorIcon, Rect, Ui, Vec2};

use super::view::View;
use crate::android::desktop::{shell::theme, TOUCH_REACH};

/// Between two terminals. A line is in its middle.
const GAP: f32 = 7.0;

/// A terminal, and the parts that others took of its place, one after the other. Each of them can
/// have given away parts of its own since.
pub struct Split {
    view: View,
    others: Vec<Part>,
}

struct Part {
    /// Or at the right.
    below: bool,
    /// How much of the place is left, from 0 to 1.
    left: f32,
    /// The pointer drags the edge.
    held: bool,
    split: Split,
}

impl Split {
    pub fn new(view: View) -> Self {
        let others = Vec::new();
        Self { view, others }
    }

    pub fn views(&self) -> Vec<&View> {
        let others = self.others.iter().flat_map(|it| it.split.views());
        [&self.view].into_iter().chain(others).collect()
    }

    pub fn views_mut(&mut self) -> Vec<&mut View> {
        let others = self.others.iter_mut().flat_map(|it| it.split.views_mut());
        [&mut self.view].into_iter().chain(others).collect()
    }

    pub fn ids(&self) -> Vec<RawFd> {
        self.views().into_iter().map(View::id).collect()
    }

    /// The one that was used last.
    pub fn active(&mut self) -> &mut View {
        let others = self.others.iter_mut().map(|it| it.split.active());
        others.fold(
            &mut self.view,
            |last, it| {
                if it.used >= last.used {
                    it
                } else {
                    last
                }
            },
        )
    }

    /// Give half of the active one's place to a new one.
    pub fn add(&mut self, view: View, below: bool) {
        let active = self.active().id();
        let mut others = self.others.iter_mut();
        match others.find(|it| it.split.ids().contains(&active)) {
            Some(it) => it.split.add(view, below),
            None => self.others.push(Part {
                below,
                left: 0.5,
                held: false,
                split: Self::new(view),
            }),
        }
    }

    /// Neighbors take the place of those that go. Returns whether any stays.
    pub fn retain(&mut self, stays: &impl Fn(&View) -> bool) -> bool {
        self.others.retain_mut(|it| it.split.retain(stays));
        if stays(&self.view) {
            return true;
        }
        let Some(Part { split, .. }) = self.others.pop() else {
            return false;
        };
        self.view = split.view;
        self.others.extend(split.others);
        true
    }

    /// The closest one in this direction.
    pub fn next_to_active(&mut self, way: Vec2) -> Option<&mut View> {
        let rect = self.active().rect;
        let from = rect.center() + rect.size() * way / 2.0;
        let views = self.views_mut().into_iter();
        // `Rect::clamp` panics once one has no room left.
        let views = views.map(|it| (from.max(it.rect.min).min(it.rect.max) - from, it));
        let ahead = views.filter(|(to, _)| to.dot(way) > 0.0);
        let next = ahead.min_by(|(a, _), (b, _)| a.length().total_cmp(&b.length()));
        next.map(|(_, view)| view)
    }

    /// Tell each terminal its place. The edges between them can be dragged while the pointer is
    /// `free`. Returns whether it still is.
    pub fn arrange(&mut self, ui: &Ui, mut rect: Rect, mut free: bool) -> bool {
        let (touches, pressed, down, pointer) = ui.input(|it| {
            let pointer = &it.pointer;
            (
                it.any_touches(),
                pointer.primary_pressed(),
                pointer.primary_down(),
                pointer.latest_pos(),
            )
        });
        for part in &mut self.others {
            if let (true, Some(at)) = (part.held, pointer) {
                let left = (at - rect.min) / rect.size();
                let left = if part.below { left.y } else { left.x };
                part.left = left.clamp(0.1, 0.9);
            }
            let (mut first, mut second, half) = if part.below {
                let (top, bottom) = rect.split_top_bottom_at_fraction(part.left);
                (top, bottom, vec2(0.0, GAP / 2.0))
            } else {
                let (left, right) = rect.split_left_right_at_fraction(part.left);
                (left, right, vec2(GAP / 2.0, 0.0))
            };
            let edge = Rect::from_min_max(second.min, first.max);
            first.max -= half;
            second.min += half;

            let reach = if touches { TOUCH_REACH } else { 0.0 };
            let over = free && ui.rect_contains_pointer(edge.expand(GAP / 2.0 + reach));
            part.held = down && (part.held || pressed && over);
            if part.held || over {
                ui.ctx().set_cursor_icon(match part.below {
                    true => CursorIcon::ResizeVertical,
                    false => CursorIcon::ResizeHorizontal,
                });
            }
            let color = theme::LIGHT.gamma_multiply(if part.held { 0.5 } else { 0.18 });
            // Up to the line of the edge that it meets.
            let line = edge.expand2(Vec2::splat(GAP / 2.0) - half * (1.0 - 1.0 / GAP));
            ui.painter().rect_filled(line, 0.0, color);
            free &= !part.held;
            free = part.split.arrange(ui, second, free);
            rect = first;
        }
        self.view.rect = rect;
        free
    }
}
