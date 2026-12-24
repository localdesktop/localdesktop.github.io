//! The one screen, and how much everything on it is scaled up.

use egui::{pos2, vec2, Rect, Vec2};
use wayland_protocols::{
    wp::{
        fractional_scale::v1::server::{
            wp_fractional_scale_manager_v1::{self, WpFractionalScaleManagerV1},
            wp_fractional_scale_v1::WpFractionalScaleV1,
        },
        viewporter::server::{
            wp_viewport::{self, WpViewport},
            wp_viewporter::{self, WpViewporter},
        },
    },
    xdg::xdg_output::zv1::server::{
        zxdg_output_manager_v1::{self, ZxdgOutputManagerV1},
        zxdg_output_v1::ZxdgOutputV1,
    },
};
use wayland_server::{
    protocol::{
        wl_output::{Mode, Subpixel, Transform, WlOutput},
        wl_surface::WlSurface,
    },
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use super::{Inert, Server};

const NAME: &str = "screen";

#[derive(Clone, Copy, PartialEq)]
pub struct Screen {
    /// In pixels.
    pub width: i32,
    pub height: i32,
    /// Pixels per point.
    pub scale: f32,
}

impl Default for Screen {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            scale: 1.0,
        }
    }
}

impl Screen {
    pub fn size(&self) -> Vec2 {
        vec2(self.width as f32, self.height as f32) / self.scale
    }

    pub fn rect(&self) -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), self.size())
    }

    /// To the nearest whole pixel, or what clients drew would be blurred.
    pub fn snap(&self, at: egui::Pos2) -> egui::Pos2 {
        ((at.to_vec2() * self.scale).round() / self.scale).to_pos2()
    }

    pub fn snap_rect(&self, rect: Rect) -> Rect {
        Rect::from_min_max(self.snap(rect.min), self.snap(rect.max))
    }
}

impl Server {
    /// Returns whether it is another one than before.
    pub fn resize(&mut self, screen: Screen) -> bool {
        if std::mem::replace(&mut self.screen, screen) == screen {
            return false;
        }
        // Only counts once the screen itself is `done`.
        for output in &self.seat.xdg_outputs {
            self.describe_logical(output);
        }
        for output in &self.seat.outputs {
            self.describe(output);
        }
        for surface in self.surfaces.values() {
            self.announce_scale(&surface.id);
        }
        self.stale_layout = true;
        true
    }

    fn describe(&self, output: &WlOutput) {
        let Screen {
            width,
            height,
            scale,
        } = self.screen;
        // About the millimeters of a screen with 160 dots per inch and point.
        let millimeters = |pixels: i32| (pixels as f32 / scale / 160.0 * 25.4) as i32;
        output.geometry(
            0,
            0,
            millimeters(width),
            millimeters(height),
            Subpixel::Unknown,
            "Local Desktop".into(),
            "Screen".into(),
            Transform::Normal,
        );
        output.mode(Mode::Current | Mode::Preferred, width, height, 60000);
        if output.version() >= 2 {
            output.scale(scale.ceil() as i32);
        }
        if output.version() >= 2 {
            output.done();
        }
    }

    fn describe_logical(&self, output: &ZxdgOutputV1) {
        let size = self.screen.size().round();
        output.logical_position(0, 0);
        output.logical_size(size.x as i32, size.y as i32);
        if output.version() < 3 {
            output.done();
        }
    }

    pub(super) fn announce_scale(&self, surface: &WlSurface) {
        let window = self.window_of_surface(surface).and_then(|it| self.find(it));
        let scale = self.screen.scale * window.map_or(1.0, |it| it.shrink(self));
        if surface.version() >= 6 {
            surface.preferred_buffer_scale(scale.ceil() as i32);
        }
        let state = self.surfaces.get(&surface.id());
        if let Some(fractional) = state.and_then(|it| it.fractional_scale.as_ref()) {
            fractional.preferred_scale((scale * 120.0).round() as u32);
        }
    }
}

impl GlobalDispatch<WlOutput, ()> for Server {
    fn bind(
        server: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlOutput>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let output = init.init(resource, Inert(()));
        if output.version() >= 4 {
            output.name(NAME.into());
            output.description("Local Desktop".into());
        }
        server.describe(&output);
        server.seat.outputs.retain(|it| it.is_alive());
        server.seat.outputs.push(output);
    }
}

impl Dispatch<ZxdgOutputManagerV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &ZxdgOutputManagerV1,
        request: zxdg_output_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zxdg_output_manager_v1::Request::GetXdgOutput { id, output } = request {
            let logical = init.init(id, Inert(()));
            if logical.version() >= 2 {
                // Qt ignores the screen until it gets this, and shows no menus.
                logical.name(NAME.into());
            }
            server.describe_logical(&logical);
            if logical.version() >= 3 && output.version() >= 2 {
                output.done();
            }
            server.seat.xdg_outputs.retain(|it| it.is_alive());
            server.seat.xdg_outputs.push(logical);
        }
    }
}

impl Dispatch<WpFractionalScaleManagerV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &WpFractionalScaleManagerV1,
        request: wp_fractional_scale_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use wp_fractional_scale_manager_v1::Request::GetFractionalScale;
        if let GetFractionalScale { id, surface } = request {
            let scale: WpFractionalScaleV1 = init.init(id, Inert(()));
            if let Some(state) = server.surfaces.get_mut(&surface.id()) {
                state.fractional_scale = Some(scale);
            }
            server.announce_scale(&surface);
        }
    }
}

impl Dispatch<WpViewporter, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WpViewporter,
        request: wp_viewporter::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wp_viewporter::Request::GetViewport { id, surface } = request {
            init.init(id, surface);
        }
    }
}

impl Dispatch<WpViewport, WlSurface> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &WpViewport,
        request: wp_viewport::Request,
        surface: &WlSurface,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(surface) = server.surfaces.get_mut(&surface.id()) else {
            return;
        };
        match request {
            // -1 takes it away.
            wp_viewport::Request::SetSource {
                x,
                y,
                width,
                height,
            } => {
                let source = Rect::from_min_size(
                    pos2(x as f32, y as f32),
                    vec2(width as f32, height as f32),
                );
                surface.pending.source = Some((width > 0.0).then_some(source));
            }
            wp_viewport::Request::SetDestination { width, height } => {
                let size = vec2(width as f32, height as f32);
                surface.pending.size = Some((width > 0).then_some(size));
            }
            wp_viewport::Request::Destroy => {
                surface.pending.source = Some(None);
                surface.pending.size = Some(None);
            }
            _ => {}
        }
    }
}
