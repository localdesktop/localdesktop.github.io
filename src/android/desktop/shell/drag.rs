//! What is dragged: its picture at the pointer, and what comes from Android.

use std::time::{Duration, Instant};

use egui::{
    emath::TSTransform, vec2, Align, Align2, Area, Color32, Context, Frame, Id, LayerId, Layout,
    Order, Pos2, Rect, Ui, Vec2,
};
use wayland_server::{
    protocol::{wl_data_device_manager::DndAction, wl_surface::WlSurface},
    Resource,
};

use super::{frame::paint_surface, notices::Notices, phone, theme, Shared, Shell};
use crate::android::{
    clipboard::AndroidDrag,
    desktop::{
        apps::files::{self, Job, News},
        server::{Icon, Selection, Server},
        windows::Target,
        Desktop,
    },
};

const PICTURE: f32 = 56.0;

/// How long apps take to forget what they thought was dragged over them.
const PAUSE: Duration = Duration::from_millis(300);

/// Who gets something from Android.
pub enum To {
    /// An app, and where it was dropped there.
    App(WlSurface, Vec2),
    /// The user, and whether he wants to open it.
    User(bool),
}

/// Something from Android.
pub struct Arrival {
    start: Instant,
    /// Copies files, which the app gets once they are here.
    job: Option<Job>,
    to: To,
    /// On the screen.
    place: Pos2,
    /// What the app gets, or what went wrong.
    done: Option<Result<Selection, String>>,
}

impl Desktop {
    pub fn android_drag(&mut self, drag: AndroidDrag) {
        match drag {
            // The phone's screen is a trackpad.
            AndroidDrag::Over(..) if self.trackpad => {}
            AndroidDrag::Over(at, may_be_text) => {
                self.server.start_android_drag(may_be_text);
                self.move_to(at / self.scale());
            }
            AndroidDrag::Left => self.server.drag_over(Target::Nothing),
            AndroidDrag::Ended(taken) => self.server.android_drag_ended(taken),
            AndroidDrag::Dropped(files, text) => {
                let place = self.server.seat.pointer;
                let Some((to, at)) = self.server.drop_from_android(files.as_ref()) else {
                    return;
                };
                let job = files.and_then(|it| files::receive(&self.shell.ctx, it, "Downloads"));
                let mut arrival = Arrival::new(job, To::App(to, at), place);
                arrival.done = (!text.is_empty()).then(|| Ok(text.into()));
                self.shell.arrivals.push(arrival);
                self.shell.repaint();
            }
        }
    }
}

impl Shell {
    pub(super) fn drag(&mut self, ctx: &Context, server: &mut Server) {
        server.answer_drag(self.shared.drag.take());
        show(ctx, server);
        let (notices, shared) = (&mut self.notices, &mut self.shared);
        self.arrivals
            .retain_mut(|it| it.goes_on(ctx, server, notices, shared));
    }
}

fn show(ctx: &Context, server: &Server) {
    let Some(drag) = &server.data.drag else {
        return;
    };
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("dragged")));
    let at = server.seat.pointer;
    match drag.icon() {
        None => {}
        Some(Icon::Surface(surface)) => {
            let offset = server.surfaces.get(&surface.id()).map(|it| it.offset);
            let place = at + offset.unwrap_or_default();
            let place = TSTransform::from_translation(place.to_vec2());
            paint_surface(&painter, server, server.pointer_screen(), surface, place);
        }
        Some(Icon::Files(picture, count)) => {
            let size = picture.resolution_vec2();
            let size = size * (PICTURE / size.max_elem());
            let rect = Rect::from_center_size(at, size);
            let rect = server.pointer_screen().snap_rect(rect);
            let all = Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0));
            let tint = Color32::WHITE.gamma_multiply(0.8);
            painter.image(picture.id(), rect, all, tint);
            let palette = theme::palette(&ctx.global_style().visuals);
            let badge = |at, text: String| {
                let font = theme::bold(theme::SMALL_TEXT);
                let text = painter.layout_no_wrap(text, font, palette.on_chosen);
                let size = vec2((text.size().x + 12.0).max(22.0), 22.0);
                let badge = Rect::from_center_size(at, size);
                painter.rect_filled(badge, 11, palette.chosen);
                let place = Align2::CENTER_CENTER.align_size_within_rect(text.size(), badge);
                painter.galley(place.min, text, palette.on_chosen);
            };
            if *count > 1 {
                badge(rect.right_top(), count.to_string());
            }
            if drag.action == DndAction::Copy {
                badge(rect.right_bottom(), "+".into());
            }
        }
    }
}

impl Arrival {
    pub fn new(job: Option<Job>, to: To, place: Pos2) -> Self {
        Self {
            start: Instant::now(),
            job,
            to,
            place,
            done: None,
        }
    }

    /// Returns false once it is over.
    fn goes_on(
        &mut self,
        ctx: &Context,
        server: &mut Server,
        notices: &mut Notices,
        shared: &mut Shared,
    ) -> bool {
        let news = self.job.as_ref().map(|it| it.news.try_recv());
        if let Some(Ok(News::Done(files, error))) = news {
            if let To::User(opens) = self.to {
                phone::received(ctx, &files, opens, notices, shared);
            }
            self.done = Some(error.map_or_else(|| Ok(files[..].into()), Err));
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        match (&self.done, &self.job) {
            (Some(Ok(what)), _) => {
                let To::App(to, at) = &self.to else {
                    return false;
                };
                // Also the one before this, until the app took it.
                if server.data.drag.is_some() || self.start.elapsed() < PAUSE {
                    return true;
                }
                if to.is_alive() {
                    server.deliver(what.clone(), to.clone(), *at);
                }
                false
            }
            (Some(Err(error)), _) => !self.card(ctx, server, |ui| {
                ui.label(error);
                ui.button("Close").clicked()
            }),
            (None, Some(job)) => !job.is_slow() || !self.card(ctx, server, |ui| job.show(ui)),
            (None, None) => false,
        }
    }

    fn card(&self, ctx: &Context, server: &Server, add: impl FnOnce(&mut Ui) -> bool) -> bool {
        let area = Area::new(Id::unique(("arrival", self.start)));
        let area = area.order(Order::Foreground).pivot(Align2::CENTER_CENTER);
        // Android only drops on the phone, which is the one screen then.
        let room = server.screens[0].work_area();
        let area = area.constrain_to(room).fixed_pos(self.place);
        let shown = area.show(ctx, |ui| {
            let frame = Frame::popup(ui.style()).inner_margin(12);
            let layout = Layout::left_to_right(Align::Center);
            frame.show(ui, |ui| {
                ui.allocate_ui_with_layout(vec2(320.0, 32.0), layout, add)
                    .inner
            })
        });
        shown.inner.inner
    }
}
