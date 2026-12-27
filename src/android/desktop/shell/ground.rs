//! What is behind the windows.

use std::{f32::consts::TAU, time::Duration};

use egui::{
    pos2, vec2, Color32, Context, Id, LayerId, Painter, Pos2, Rect, TextureHandle, Theme, Ui,
    UiBuilder, Vec2,
};

use super::{icons, theme, Shell};
use crate::android::desktop::{
    apps::files::Browser,
    server::{Screen, Server},
};

impl Shell {
    /// The files in the folder the user chose for the desktop, on the first screen.
    pub(super) fn icons(&mut self, ctx: &Context, server: &Server) {
        let Some(folder) = &self.shared.settings.desktop else {
            return;
        };
        if self.icons.is_none() {
            self.icons = Browser::for_desktop(ctx, folder);
        }
        let focused = server.focus.is_none() && !self.covers_windows();
        let Some(icons) = &mut self.icons else {
            return;
        };
        let room = server.screens[0].work_area();
        // Dark, because names are light on any picture.
        let builder = UiBuilder::new()
            .max_rect(room.translate(vec2(0.0, -server.pan)))
            .style(ctx.style_of(Theme::Dark));
        let mut ui = Ui::new(ctx.clone(), Id::unique("icons"), builder);
        ui.set_opacity(1.0 - self.switcher.part);
        if !focused {
            theme::rest(ui.visuals_mut());
        }
        if let Some(text) = icons.icons(&mut ui, &mut self.shared, focused) {
            self.notices.tell(ctx, text, Vec::new());
        }
    }
}

pub fn show(ctx: &Context, server: &Server) {
    for screen in &server.screens {
        show_on(ctx, server, screen);
    }
}

fn show_on(ctx: &Context, server: &Server, screen: &Screen) {
    let area = screen.rect();
    let painter = Painter::new(ctx.clone(), LayerId::background(), area);
    let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    painter.image(glow(ctx).id(), area, all, Color32::WHITE);
    // Its picture is a square, in which its feet are this far above the lower edge.
    let feet = 0.19;
    let size = (area.width() * 0.6).min(area.height()).round();
    let corner = area.max - vec2(size * 1.05, size * (1.0 - feet));
    let rect = Rect::from_min_size(screen.snap(corner), Vec2::splat(size));
    painter.image(
        icons::bear(ctx, size).id(),
        rect,
        all,
        theme::LIGHT.gamma_multiply(0.05),
    );
    if server.is_guest && server.focus.is_none() {
        let accent = theme::palette(&ctx.global_style().visuals).accent;
        waiting(&painter, area.center(), accent);
    }
}

/// Another desktop is about to draw. This turns in steps, because more frames would slow it down.
fn waiting(painter: &Painter, center: Pos2, accent: Color32) {
    const DOTS: u32 = 8;
    let ctx = painter.ctx();
    let newest = (ctx.input(|it| it.time) * DOTS as f64) as u32;
    for dot in 0..DOTS {
        let turn = Vec2::angled(dot as f32 / DOTS as f32 * TAU);
        let age = (newest + DOTS - dot) % DOTS;
        let color = accent.gamma_multiply(1.0 - age as f32 / DOTS as f32);
        painter.circle_filled(center + turn * 16.0, 3.5, color);
    }
    ctx.request_repaint_after(Duration::from_secs(1) / DOTS);
}

/// A light from below that fades towards the other sides, to be stretched over the screen.
pub fn glow(ctx: &Context) -> TextureHandle {
    let visuals = &ctx.global_style().visuals;
    let accent = theme::palette(visuals).accent;
    let strength = if visuals.dark_mode { 0.25 } else { 0.5 };
    let [bright, dark] =
        [strength, strength * 0.45].map(|part| theme::NIGHT.lerp_to_gamma(accent, part).to_hex());
    let draw = || {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"><radialGradient id="a" gradientUnits="userSpaceOnUse" cx="0" cy="0" r="1" gradientTransform="translate(.72 1) scale(.9 1.2)"><stop stop-color="{bright}"/><stop offset="1" stop-color="{dark}"/></radialGradient><path d="M0 0h1v1H0z" fill="url(#a)"/></svg>"##
        )
        .into_bytes()
    };
    icons::svg(ctx, &format!("glow {bright} {dark}"), draw, 64.0)
}
