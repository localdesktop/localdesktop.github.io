//! `xdg_popup`: menus and tooltips of Linux apps.

use std::sync::{Mutex, PoisonError};

use egui::{emath::TSTransform, vec2, Align2, Rangef, Rect, Vec2};
use wayland_protocols::xdg::shell::server::{
    xdg_popup::{self, XdgPopup},
    xdg_positioner::{self, ConstraintAdjustment, XdgPositioner},
    xdg_surface::XdgSurface,
};
use wayland_server::{
    backend::ClientId, protocol::wl_surface::WlSurface, Client, DataInit, Dispatch, DisplayHandle,
    Resource, WEnum,
};

use super::{surface::rect, Server};

/// Where a client wants a popup, relative to its parent's window.
#[derive(Clone)]
pub struct Positioner {
    size: Vec2,
    beside: Rect,
    /// The point of `beside` it touches.
    anchor: Align2,
    /// The corner of the popup that is there.
    corner: Align2,
    offset: Vec2,
    adjustment: ConstraintAdjustment,
}

impl Default for Positioner {
    fn default() -> Self {
        Self {
            size: Vec2::ZERO,
            beside: Rect::ZERO,
            anchor: Align2::CENTER_CENTER,
            corner: Align2::CENTER_CENTER,
            offset: Vec2::ZERO,
            adjustment: ConstraintAdjustment::None,
        }
    }
}

impl Positioner {
    pub fn of(object: &XdgPositioner) -> Option<Self> {
        let positioner = object.data::<Mutex<Self>>()?.lock();
        Some(positioner.unwrap_or_else(PoisonError::into_inner).clone())
    }

    /// Within `bounds`, as far as the client allows to flip, move and shrink it.
    fn place(&self, bounds: Rect) -> Rect {
        use ConstraintAdjustment as Adjust;
        let x = [Adjust::FlipX, Adjust::SlideX, Adjust::ResizeX];
        let y = [Adjust::FlipY, Adjust::SlideY, Adjust::ResizeY];
        Rect::from_x_y_ranges(
            self.place_along(0, bounds.x_range(), x),
            self.place_along(1, bounds.y_range(), y),
        )
    }

    /// The same for x or y alone.
    fn place_along(
        &self,
        axis: usize,
        bounds: Rangef,
        [flip, slide, shrink]: [ConstraintAdjustment; 3],
    ) -> Rangef {
        let size = self.size[axis];
        let place = |anchor: Align2, corner: Align2, offset: Vec2| {
            let at = anchor.pos_in_rect(&self.beside) + offset;
            let start = corner.anchor_size(at, self.size).min[axis];
            Rangef::new(start, start + size)
        };
        let fits = |it: Rangef| it.min >= bounds.min && it.max <= bounds.max;
        let may = |adjustment| self.adjustment.contains(adjustment);

        let mut range = place(self.anchor, self.corner, self.offset);
        if !fits(range) && may(flip) {
            let flipped = place(self.anchor.flipped(), self.corner.flipped(), -self.offset);
            if fits(flipped) {
                range = flipped;
            }
        }
        if !fits(range) && may(slide) {
            let start = range.min.min(bounds.max - size).max(bounds.min);
            range = Rangef::new(start, start + size);
        }
        if !fits(range) && may(shrink) {
            range = range.intersection(bounds);
        }
        range
    }
}

pub struct Popup {
    pub surface: WlSurface,
    pub parent: WlSurface,
    xdg_surface: XdgSurface,
    popup: XdgPopup,
    positioner: Positioner,
    /// Relative to the parent's window.
    rect: Rect,
    /// It gets the input until a click elsewhere closes it.
    pub grabs: bool,
}

impl Server {
    pub(super) fn open_popup(
        &mut self,
        surface: &WlSurface,
        xdg_surface: &XdgSurface,
        popup: XdgPopup,
        parent: WlSurface,
        positioner: Positioner,
    ) {
        let mut popup = Popup {
            surface: surface.clone(),
            parent,
            xdg_surface: xdg_surface.clone(),
            popup,
            positioner,
            rect: Rect::ZERO,
            grabs: false,
        };
        popup.rect = self.place_popup(&popup);
        self.popups.push(popup);
        self.announce_scale(surface);
    }

    fn place_popup(&self, popup: &Popup) -> Rect {
        let parent = self.origin(&popup.parent).unwrap_or_default();
        let window = self.window_of_surface(&popup.parent);
        let window = window.and_then(|it| self.find(it));
        let screen = window.map_or(self.pointer_screen(), |it| self.screen(it.screen));
        let room = parent.inverse() * self.in_sight(screen);
        popup.positioner.place(room)
    }

    /// Where the window or popup of this surface is on the screen.
    fn origin(&self, surface: &WlSurface) -> Option<TSTransform> {
        if let Some(popup) = self.popups.iter().find(|it| it.surface == *surface) {
            let offset = TSTransform::from_translation(popup.rect.min.to_vec2());
            return Some(self.origin(&popup.parent)? * offset);
        }
        let window = self.find(self.window_of_surface(surface)?)?;
        let corner = window.content_rect(self).min;
        Some(TSTransform::new(corner.to_vec2(), window.shrink(self)))
    }

    /// The same for the surface itself, which can have a shadow around the window or popup.
    pub fn to_screen(&self, surface: &WlSurface) -> Option<TSTransform> {
        let shadow = self.geometry(surface).min.to_vec2();
        Some(self.origin(surface)? * TSTransform::from_translation(-shadow))
    }

    pub(super) fn commit_popup(&mut self, surface: &WlSurface) {
        let Some(state) = self.surfaces.get_mut(&surface.id()) else {
            return;
        };
        if state.xdg_configured.is_none() {
            state.xdg_configured = Some(0);
            self.configure_popup(surface);
        }
    }

    fn configure_popup(&mut self, surface: &WlSurface) {
        let serial = self.serial();
        if let Some(popup) = self.popups.iter().find(|it| it.surface == *surface) {
            let min = popup.rect.min.round();
            let size = popup.rect.size().round();
            popup
                .popup
                .configure(min.x as i32, min.y as i32, size.x as i32, size.y as i32);
            popup.xdg_surface.configure(serial);
        }
    }

    /// Close all menus, but not those of the app a click goes to: it does that itself, and a click
    /// on the button of an open menu would open it again.
    pub fn close_popups(&mut self, clicked: Option<&WlSurface>) {
        for popup in self.popups.iter_mut().rev() {
            let id = popup.surface.id();
            let same_app = clicked.is_some_and(|it| it.id().same_client_as(&id));
            if !same_app && std::mem::take(&mut popup.grabs) {
                popup.popup.popup_done();
            }
        }
        self.focus_keyboard();
    }
}

impl Dispatch<XdgPopup, WlSurface> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &XdgPopup,
        request: xdg_popup::Request,
        surface: &WlSurface,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(index) = server.popups.iter().position(|it| it.surface == *surface) else {
            return;
        };
        match request {
            xdg_popup::Request::Grab { .. } => {
                server.popups[index].grabs = true;
                server.focus_keyboard();
            }
            xdg_popup::Request::Reposition { positioner, token } => {
                if let Some(positioner) = Positioner::of(&positioner) {
                    server.popups[index].positioner = positioner;
                }
                let rect = server.place_popup(&server.popups[index]);
                let popup = &mut server.popups[index];
                popup.rect = rect;
                popup.popup.repositioned(token);
                server.configure_popup(surface);
                server.stale_layout = true;
            }
            _ => {}
        }
    }

    fn destroyed(server: &mut Self, _: ClientId, popup: &XdgPopup, surface: &WlSurface) {
        // Those on top of it can't be anywhere without it.
        let gone = |it: &Popup| it.popup == *popup || it.parent == *surface;
        server.popups.retain(|it| !gone(it));
        server.end_role(surface);
        server.stale_layout = true;
        server.focus_keyboard();
    }
}

impl Dispatch<XdgPositioner, Mutex<Positioner>> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &XdgPositioner,
        request: xdg_positioner::Request,
        positioner: &Mutex<Positioner>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mut positioner = positioner.lock().unwrap_or_else(PoisonError::into_inner);
        use xdg_positioner::Request;
        match request {
            Request::SetSize { width, height } => {
                positioner.size = vec2(width as f32, height as f32);
            }
            Request::SetAnchorRect {
                x,
                y,
                width,
                height,
            } => positioner.beside = rect(x, y, width, height),
            Request::SetAnchor {
                anchor: WEnum::Value(anchor),
            } => positioner.anchor = align(anchor as u32),
            // It says to which side the popup opens, so the corner is on the opposite one.
            Request::SetGravity {
                gravity: WEnum::Value(gravity),
            } => positioner.corner = align(gravity as u32).flipped(),
            Request::SetConstraintAdjustment {
                constraint_adjustment: WEnum::Value(adjustment),
            } => positioner.adjustment = adjustment,
            Request::SetOffset { x, y } => positioner.offset = vec2(x as f32, y as f32),
            _ => {}
        }
    }
}

/// `xdg_positioner` numbers anchors and gravities the same way.
fn align(edges: u32) -> Align2 {
    match edges {
        1 => Align2::CENTER_TOP,
        2 => Align2::CENTER_BOTTOM,
        3 => Align2::LEFT_CENTER,
        4 => Align2::RIGHT_CENTER,
        5 => Align2::LEFT_TOP,
        6 => Align2::LEFT_BOTTOM,
        7 => Align2::RIGHT_TOP,
        8 => Align2::RIGHT_BOTTOM,
        _ => Align2::CENTER_CENTER,
    }
}
