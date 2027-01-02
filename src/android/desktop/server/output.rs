//! The screens, and how much everything on them is scaled up.

use egui::{pos2, vec2, Pos2, Rect, Vec2};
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
    backend::GlobalId,
    protocol::{
        wl_output::{Mode, Subpixel, Transform, WlOutput},
        wl_surface::WlSurface,
    },
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use super::{is_x11, Inert, Server};
use crate::android::desktop::settings::DockPosition;

/// Android's id of the phone's own display.
pub const PHONE: i32 = 0;

/// All of them share one area, side by side.
#[derive(Clone)]
pub struct Screen {
    /// Android's id of its display.
    pub id: i32,
    /// No two have the same.
    pub name: String,
    /// In pixels.
    pub width: i32,
    pub height: i32,
    /// Pixels per point.
    pub scale: f32,
    /// Its upper left corner in the area, in points.
    pub origin: Pos2,
    /// The virtual desktop it shows: see `Server::spaces`.
    pub space: usize,
    /// The height of the bar above the windows, and the room taken by the dock on `dock_side`.
    pub panel: f32,
    pub dock: f32,
    pub dock_side: DockPosition,
    /// What it shows is no longer up to date.
    pub is_stale: bool,
    global: Option<GlobalId>,
}

impl Screen {
    pub fn new(id: i32, name: String, (width, height): (i32, i32), scale: f32) -> Self {
        Self {
            id,
            name,
            width,
            height,
            scale,
            origin: Pos2::ZERO,
            space: 0,
            panel: 0.0,
            dock: 0.0,
            dock_side: DockPosition::Bottom,
            is_stale: true,
            global: None,
        }
    }

    pub fn size(&self) -> Vec2 {
        vec2(self.width as f32, self.height as f32) / self.scale
    }

    pub fn rect(&self) -> Rect {
        Rect::from_min_size(self.origin, self.size())
    }

    /// Without the bar and the dock.
    pub fn work_area(&self) -> Rect {
        let mut area = self.rect();
        area.min.y += self.panel;
        match self.dock_side {
            DockPosition::Bottom => area.max.y -= self.dock,
            DockPosition::Left => area.min.x += self.dock,
            DockPosition::Right => area.max.x -= self.dock,
        }
        area
    }

    /// To the nearest whole pixel, or what clients drew would be blurred.
    pub fn snap(&self, at: Pos2) -> Pos2 {
        ((at.to_vec2() * self.scale).round() / self.scale).to_pos2()
    }

    pub fn snap_rect(&self, rect: Rect) -> Rect {
        Rect::from_min_max(self.snap(rect.min), self.snap(rect.max))
    }

    /// How large it is, and everything on it.
    pub fn mode(&self) -> (i32, i32, f32) {
        (self.width, self.height, self.scale)
    }
}

impl Server {
    /// The one of this display, or the first if that is gone.
    pub fn screen(&self, id: i32) -> &Screen {
        let screen = self.screens.iter().find(|it| it.id == id);
        screen.unwrap_or(&self.screens[0])
    }

    /// New windows open on it.
    pub fn pointer_screen(&self) -> &Screen {
        let x = self.seat.pointer.x;
        let screen = self.screens.iter().rfind(|it| it.origin.x <= x);
        screen.unwrap_or(&self.screens[0])
    }

    /// Where the pointer comes to on the way `to` there: screens can have different heights, and
    /// up to 4 points between them.
    pub fn reach(&self, to: Pos2) -> Pos2 {
        let leaves = |it: &&Screen| to.x < it.rect().right();
        let screen = if to.x < self.seat.pointer.x {
            self.screens.iter().rfind(|it| it.origin.x <= to.x)
        } else {
            self.screens.iter().find(leaves).or(self.screens.last())
        };
        let screen = screen.unwrap_or(&self.screens[0]);
        let rect = screen.rect();
        to.clamp(rect.min, rect.max - Vec2::splat(1.0 / screen.scale))
    }

    /// These are the screens from now on, from left to right. Returns those with another size than
    /// before.
    pub fn set_screens(&mut self, mut screens: Vec<Screen>) -> Vec<i32> {
        let mut resized = Vec::new();
        let mut left = 0.0;
        for screen in &mut screens {
            screen.origin.x = left;
            // Whole pixels at every scale.
            left = (screen.rect().right() / 4.0).ceil() * 4.0;
            let old = self.screens.iter().find(|it| it.id == screen.id);
            if old.is_none_or(|it| it.mode() != screen.mode()) {
                resized.push(screen.id);
            }
            if let Some(old) = old {
                (screen.space, screen.global) = (old.space, old.global.clone());
                (screen.panel, screen.dock, screen.dock_side) =
                    (old.panel, old.dock, old.dock_side);
            }
            if screen.global.is_none() {
                let global = self
                    .display
                    .create_global::<Self, WlOutput, _>(4, screen.id);
                screen.global = Some(global);
            }
        }
        let places = |all: &[Screen]| all.iter().map(|it| (it.id, it.origin)).collect::<Vec<_>>();
        if resized.is_empty() && places(&self.screens) == places(&screens) {
            return resized;
        }
        // The pointer stays where it is on its screen.
        let old = self.pointer_screen();
        let at = (self.seat.pointer - old.origin) * old.scale;
        if let Some(new) = screens.iter().find(|it| it.id == old.id) {
            self.seat.pointer = new.origin + at / new.scale;
        }
        let gone = |it: &Screen| !screens.iter().any(|new| new.id == it.id);
        for old in self.screens.iter().filter(|it| gone(it)) {
            let windows = self.windows.iter_mut().filter(|it| it.screen == old.id);
            windows.for_each(|it| it.leaves(old));
            if let Some(global) = &old.global {
                self.display.disable_global::<Self>(global.clone());
            }
        }
        self.screens = screens;
        self.announce_screens();
        self.stale_layout = true;
        resized
    }

    pub fn announce_screens(&self) {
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
    }

    fn describe(&self, output: &WlOutput) {
        let Some(screen) = self.screen_of_output(output) else {
            return;
        };
        let scale = screen.scale;
        // About the millimeters of a screen with 160 dots per inch and point.
        let millimeters = |pixels: i32| (pixels as f32 / scale / 160.0 * 25.4) as i32;
        output.geometry(
            screen.origin.x as i32,
            screen.origin.y as i32,
            millimeters(screen.width),
            millimeters(screen.height),
            Subpixel::Unknown,
            "Local Desktop".into(),
            "Screen".into(),
            Transform::Normal,
        );
        let mode = Mode::Current | Mode::Preferred;
        output.mode(mode, screen.width, screen.height, 60000);
        if output.version() >= 2 {
            output.scale(scale.ceil() as i32);
        }
        if output.version() >= 2 {
            output.done();
        }
    }

    /// `None` if it is gone.
    pub(super) fn screen_of_output(&self, output: &impl Resource) -> Option<&Screen> {
        let Inert(id) = output.data::<Inert<i32>>()?;
        self.screens.iter().find(|it| it.id == *id)
    }

    fn describe_logical(&self, output: &ZxdgOutputV1) {
        let Some(screen) = self.screen_of_output(output) else {
            return;
        };
        let size = screen.size().round();
        output.logical_position(screen.origin.x as i32, screen.origin.y as i32);
        output.logical_size(size.x as i32, size.y as i32);
        if output.version() < 3 {
            output.done();
        }
    }

    pub(super) fn announce_scale(&self, surface: &WlSurface) {
        let window = self.window_of_surface(surface).and_then(|it| self.find(it));
        // Anything else is at the pointer, which can go everywhere.
        let scale = window.map_or(self.scale(), |it| it.scale(self));
        if surface.version() >= 6 {
            surface.preferred_buffer_scale(scale.ceil() as i32);
        }
        let state = self.surfaces.get(&surface.id());
        if let Some(fractional) = state.and_then(|it| it.fractional_scale.as_ref()) {
            fractional.preferred_scale((scale * 120.0).round() as u32);
        }
    }

    /// The largest of all screens.
    pub fn scale(&self) -> f32 {
        let scales = self.screens.iter().map(|it| it.scale);
        scales.fold(0.0, f32::max)
    }

    pub fn announce_all_screens(&mut self) {
        let surfaces = self.surfaces.values().map(|it| it.id.clone());
        for surface in surfaces.collect::<Vec<_>>() {
            self.announce_screen(&surface);
        }
    }

    /// Tell a client which screen shows this surface, if it wasn't told yet.
    pub fn announce_screen(&mut self, surface: &WlSurface) {
        let window = self.window_of_surface(surface).and_then(|it| self.find(it));
        let now = window.map_or(self.pointer_screen().id, |it| it.screen);
        let state = self.surfaces.get_mut(&surface.id());
        let Some(state) = state.filter(|it| it.has_pixels()) else {
            return;
        };
        let before = state.on.replace(now);
        if before == Some(now) {
            return;
        }
        let outputs = self.seat.outputs.iter();
        for output in outputs.filter(|it| it.id().same_client_as(&surface.id())) {
            let of = output.data::<Inert<i32>>().map(|it| it.0);
            if of == Some(now) {
                surface.enter(output);
            } else if of == before && self.screen_of_output(output).is_some() {
                surface.leave(output);
            }
        }
    }
}

impl GlobalDispatch<WlOutput, i32> for Server {
    fn bind(
        server: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlOutput>,
        id: &i32,
        init: &mut DataInit<'_, Self>,
    ) {
        let output = init.init(resource, Inert(*id));
        if output.version() >= 4 {
            output.name(server.screen(*id).name.clone());
            output.description("Local Desktop".into());
        }
        server.describe(&output);
        // It may not have known the screen yet when something of it moved there.
        let there = server.surfaces.values().filter(|it| it.on == Some(*id));
        for surface in there.filter(|it| it.id.id().same_client_as(&output.id())) {
            surface.id.enter(&output);
        }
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
            let screen = server.screen_of_output(&output);
            let screen = screen.unwrap_or(&server.screens[0]);
            let logical = init.init(id, Inert(screen.id));
            if logical.version() >= 2 {
                // Qt ignores the screen until it gets this, and shows no menus.
                logical.name(screen.name.clone());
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
            // Until the X server has a window on a screen, it rounds the scale for its apps.
            let surfaces = server.surfaces.values().map(|it| it.id.id());
            let of_client = surfaces.filter(|it| it.same_client_as(&surface.id()));
            if is_x11(&surface) && of_client.count() == 1 {
                let mut outputs = server.seat.outputs.iter();
                let output = outputs.find(|it| it.id().same_client_as(&surface.id()));
                output.inspect(|it| surface.enter(it));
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
