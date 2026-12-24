//! The virtual desktops of a screen: how they slide to the side, and their pictures above all
//! windows.

use std::collections::HashMap;

use egui::{
    emath::{easing, TSTransform},
    epaint::RectShape,
    pos2, vec2, Color32, Context, Id, Painter, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2,
};

use super::{
    frame::paint_surface, ground::glow, icons, switcher::Switcher, theme, widgets, Action, Shared,
};
use crate::android::desktop::{
    server::{Screen, Server},
    windows::{Content, Window},
};

/// Seconds to slide to another one.
const ANIMATION: f64 = 0.2;
const GAP: f32 = 14.0;
/// Of the place for a new one.
const NEW: f32 = 48.0;

/// How far the screens are on the way to another virtual desktop, by their ids.
#[derive(Default)]
pub struct Slides(HashMap<i32, Slide>);

struct Slide {
    /// The one that was shown before, and until when some of it is.
    from: Option<(usize, f64)>,
    to: usize,
    /// What is left of the way.
    rest: f32,
}

impl Slides {
    pub fn follow(&mut self, ctx: &Context, server: &Server) {
        let now = ctx.input(|it| it.time);
        for screen in &server.screens {
            let slide = self.0.entry(screen.id).or_insert(Slide {
                from: None,
                to: screen.space,
                rest: 0.0,
            });
            let last = std::mem::replace(&mut slide.to, screen.space);
            if last != screen.space {
                slide.from = Some((last, now + ANIMATION));
            }
            slide.from.take_if(|(_, end)| *end <= now);
            let Some((_, end)) = slide.from else { continue };
            slide.rest = 1.0 - easing::cubic_out((1.0 - (end - now) / ANIMATION) as f32);
            ctx.request_repaint();
        }
    }

    /// How far a virtual desktop is to the side, in widths of its screen. `None` if it can't be
    /// seen.
    pub fn aside(&self, (screen, space): (i32, usize)) -> Option<f32> {
        let slide = self.0.get(&screen)?;
        let from = slide.from.map(|(from, _)| from);
        let side = if from < Some(slide.to) { 1.0 } else { -1.0 };
        match from {
            None => (space == slide.to).then_some(0.0),
            Some(_) if space == slide.to => Some(side * slide.rest),
            Some(from) => (space == from).then_some(side * (slide.rest - 1.0)),
        }
    }
}

/// Where the pictures of a screen's virtual desktops are, and at the end the place for a new one,
/// if the last one has windows.
fn pictures(server: &Server, screen: &Screen) -> Vec<(usize, Rect)> {
    let area = screen.work_area();
    let mut spaces = server.spaces(screen);
    let count = spaces.len() as f32;
    let new = server.new_space(screen);
    let height = height(screen);
    let room = area.width() - 2.0 * GAP - NEW;
    let width = height * screen.size().x / screen.size().y;
    let width = width.min(room / count - GAP);
    let all = count * (width + GAP) - GAP + new.map_or(0.0, |_| GAP + NEW);
    let mut left = area.center().x - all / 2.0;
    let known = spaces.len();
    spaces.extend(new);
    let places = spaces.into_iter().enumerate().map(|(index, space)| {
        let width = if index < known { width } else { NEW };
        let rect = Rect::from_min_size(pos2(left, area.top() + GAP), vec2(width, height));
        left += width + GAP;
        (space, rect)
    });
    places.collect()
}

pub fn height(screen: &Screen) -> f32 {
    (screen.work_area().height() * 0.13).clamp(48.0, 96.0)
}

/// What the pictures leave of the work area.
pub fn below(screen: &Screen) -> Rect {
    let area = screen.work_area();
    area.with_min_y(area.top() + 2.0 * GAP + height(screen))
}

/// The virtual desktop that something dropped at the pointer goes to.
pub fn target(server: &Server) -> (i32, usize) {
    let screen = server.pointer_screen();
    let mut pictures = pictures(server, screen).into_iter();
    let picture = pictures.find(|(_, rect)| rect.contains(server.seat.pointer));
    (screen.id, picture.map_or(screen.space, |(space, _)| space))
}

impl Switcher {
    /// `drops`: a window is held over it.
    pub(super) fn spaces(
        &mut self,
        ui: &Ui,
        server: &Server,
        screen: &Screen,
        shared: &mut Shared,
        drops: bool,
    ) {
        let light = theme::LIGHT;
        let pictures = pictures(server, screen);
        let new = server.new_space(screen);
        let several = pictures.len() - new.iter().len() > 1;
        for (space, rect) in pictures {
            let id = Id::unique(("space", screen.id, space));
            let response = ui.interact(rect, id, Sense::click());
            if response.clicked() {
                shared.actions.push(Action::GoTo((screen.id, space)));
                self.open = false;
            }
            let is_new = Some(space) == new;
            if is_new {
                widgets::ground(ui, &response, rect, light, true);
                icons::paint(ui, "plus", rect.center(), 20.0, light);
            } else {
                picture(ui, server, screen, shared, space, rect);
            }
            let here = drops && rect.contains(server.seat.pointer);
            let line = match (here, space == screen.space && !is_new) {
                (true, _) => Stroke::new(3.0, theme::palette(ui.visuals()).accent),
                (_, true) => Stroke::new(3.0, light),
                _ => Stroke::new(1.0, light.gamma_multiply(0.3)),
            };
            if here || !is_new {
                ui.painter()
                    .rect_stroke(rect, 0.0, line, StrokeKind::Outside);
            }
            if several && !is_new {
                let button = Rect::from_center_size(rect.right_top(), Vec2::splat(32.0));
                let close = ui.interact(button, id.with("close"), Sense::click());
                close_button(ui, &close, 10.0);
                if close.clicked() {
                    shared.actions.push(Action::CloseSpace((screen.id, space)));
                }
            }
        }
    }
}

/// At the corner of a picture.
pub fn close_button(ui: &Ui, response: &Response, radius: f32) {
    let fill = match response.hovered() {
        true => theme::RED,
        false => theme::PANEL,
    };
    let center = response.rect.center();
    ui.painter().circle_filled(center, radius, fill);
    icons::paint(ui, "close", center, radius, theme::LIGHT);
}

pub fn picture(
    ui: &Ui,
    server: &Server,
    screen: &Screen,
    shared: &Shared,
    space: usize,
    rect: Rect,
) {
    let painter = ui.painter_at(rect.intersect(ui.clip_rect()));
    let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let ground = RectShape::filled(rect, 0.0, Color32::WHITE);
    painter.add(ground.with_texture(glow(ui.ctx()).id(), all));
    let scale = rect.height() / screen.size().y;
    let corner = rect.min.to_vec2() - screen.origin.to_vec2() * scale;
    let small = TSTransform::new(corner, scale);
    let windows = server.windows.iter().filter(|it| it.is_open());
    for window in windows.filter(|it| it.desktop() == (screen.id, space)) {
        window_picture(ui, &painter, server, screen, shared, window, small);
    }
}

/// What is in a window right now, or the symbol of our own app. `small` leads there from the place
/// of the window.
pub fn window_picture(
    ui: &Ui,
    painter: &Painter,
    server: &Server,
    screen: &Screen,
    shared: &Shared,
    window: &Window,
    small: TSTransform,
) {
    let frame = small * window.frame_rect(server);
    let color = match &window.content {
        Content::App(app) => app.borrow().color(),
        Content::Client(_) => None,
    };
    let paper = theme::palette(ui.visuals()).paper;
    let line = Stroke::new(1.0, Color32::from_black_alpha(90));
    painter.rect(
        frame,
        1.0,
        color.unwrap_or(paper),
        line,
        StrokeKind::Outside,
    );
    match &window.content {
        Content::Client(client) => {
            if let Some(place) = server.to_screen(&client.surface) {
                paint_surface(painter, server, screen, &client.surface, small * place);
            }
        }
        Content::App(_) => {
            let size = (frame.size().min_elem() * 0.5).min(28.0);
            let icon = Rect::from_center_size(frame.center(), Vec2::splat(size));
            widgets::window_icon(ui, shared, window, icon);
        }
    }
}
