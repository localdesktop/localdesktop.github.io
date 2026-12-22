//! The Wayland server the Linux desktop connects to: one full-screen window and a cursor.
//!
//! All requests run on the main thread. The objects of a client that went away are destroyed in no
//! particular order, so nothing here may assume that a related object still exists. Events sent to
//! an object that is gone do nothing.

use std::{collections::HashMap, time::Instant};

use wayland_protocols::{
    wp::relative_pointer::zv1::server::{
        zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        zwp_relative_pointer_v1::ZwpRelativePointerV1,
    },
    xdg::shell::server::xdg_wm_base::XdgWmBase,
};
use wayland_server::{
    backend::ObjectId,
    protocol::{
        wl_callback::WlCallback, wl_compositor::WlCompositor, wl_keyboard::WlKeyboard,
        wl_pointer::WlPointer, wl_seat::WlSeat, wl_shm::WlShm, wl_surface::WlSurface,
    },
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use super::window::{Buffer, Surface, Window};

/// Left, top, right and bottom.
pub type Area = [i32; 4];
pub const EVERYTHING: Area = [0, 0, i32::MAX, i32::MAX];

pub fn add_area(area: &mut Option<Area>, new: Area) {
    let [left, top, right, bottom] = area.unwrap_or(new);
    *area = Some([
        left.min(new[0]),
        top.min(new[1]),
        right.max(new[2]),
        bottom.max(new[3]),
    ]);
}

pub struct Server {
    start: Instant,
    serial: u32,
    /// The screen, which windows are asked to fill.
    pub(super) size: (i32, i32),
    /// How much labwc scales the desktop up.
    pub(super) scale: f64,
    pub(super) surfaces: HashMap<ObjectId, Surface>,
    /// The last one with a picture is shown and gets the input.
    pub(super) windows: Vec<Window>,
    pub(super) focus: Option<WlSurface>,
    /// Surface and hotspot of the client's cursor.
    pub(super) cursor: Option<(WlSurface, (i32, i32))>,
    pub(super) draws_cursor: bool,
    /// What is no longer up to date on the screen.
    pub(super) damage: Option<Area>,
    /// To be told when the next frame is shown.
    pub(super) callbacks: Vec<WlCallback>,
    pub(super) pointers: Vec<WlPointer>,
    pub(super) relative_pointers: Vec<ZwpRelativePointerV1>,
    pub(super) keyboards: Vec<WlKeyboard>,
    pub(super) pointer: (f64, f64),
    pub(super) buttons: Vec<u32>,
    pub(super) keys: Vec<u32>,
    pub(super) locked_modifiers: u32,
}

impl Server {
    pub fn new(display: &DisplayHandle) -> Self {
        display.create_global::<Self, WlCompositor, _>(4, Inert(()));
        display.create_global::<Self, WlShm, _>(1, ());
        display.create_global::<Self, XdgWmBase, _>(1, Inert(()));
        display.create_global::<Self, WlSeat, _>(8, ());
        display.create_global::<Self, ZwpRelativePointerManagerV1, _>(1, Inert(()));
        Self {
            start: Instant::now(),
            serial: 0,
            size: (1920, 1080),
            scale: 1.0,
            surfaces: HashMap::new(),
            windows: Vec::new(),
            focus: None,
            cursor: None,
            draws_cursor: false,
            damage: None,
            callbacks: Vec::new(),
            pointers: Vec::new(),
            relative_pointers: Vec::new(),
            keyboards: Vec::new(),
            pointer: (0.0, 0.0),
            buttons: Vec::new(),
            keys: Vec::new(),
            locked_modifiers: 0,
        }
    }

    /// Never 0: wlroots asserts that.
    pub(super) fn serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1).max(1);
        self.serial
    }

    /// The clock of all events, in milliseconds.
    pub(super) fn time(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }

    pub fn size(&self) -> (i32, i32) {
        self.size
    }

    /// `draws_cursor`: not on the phone's screen, where the finger is the cursor.
    pub fn resize(&mut self, size: (i32, i32), scale: f64, draws_cursor: bool) {
        self.size = size;
        self.scale = scale;
        self.draws_cursor = draws_cursor;
        self.redraw();
        for window in self.windows.clone() {
            self.configure(&window);
        }
    }

    /// The screen lost what was drawn on it.
    pub fn redraw(&mut self) {
        self.damage = Some(EVERYTHING);
    }

    /// What to draw, if anything changed: where, the window, and the cursor with its position.
    pub fn picture(&mut self) -> Option<(Area, Option<&Buffer>, Option<(&Buffer, (i32, i32))>)> {
        let area = self.damage.take()?;
        let window = self.focus.as_ref().and_then(|focus| self.buffer(focus));
        Some((area, window, self.cursor_picture()))
    }

    fn buffer(&self, surface: &WlSurface) -> Option<&Buffer> {
        self.surfaces.get(&surface.id())?.buffer()
    }

    fn cursor_picture(&self) -> Option<(&Buffer, (i32, i32))> {
        let (surface, hotspot) = self.cursor.as_ref().filter(|_| self.draws_cursor)?;
        let x = self.pointer.0.round() as i32 - hotspot.0;
        let y = self.pointer.1.round() as i32 - hotspot.1;
        Some((self.buffer(surface)?, (x, y)))
    }

    /// Call before and after anything that changes the cursor.
    pub(super) fn damage_cursor(&mut self) {
        if let Some((buffer, (x, y))) = self.cursor_picture() {
            let area = [x, y, x + buffer.width, y + buffer.height];
            add_area(&mut self.damage, area);
        }
    }

    pub fn awaits_frame(&self) -> bool {
        self.damage.is_some() || !self.callbacks.is_empty()
    }

    /// The screen was refreshed: clients may draw their next frame.
    pub fn refreshed(&mut self) {
        let time = self.time();
        for callback in self.callbacks.drain(..) {
            callback.done(time);
        }
    }
}

/// User data of objects whose requests don't matter to us, and of globals that say nothing when
/// bound.
pub struct Inert<T>(pub T);

impl<I: Resource + 'static, T> Dispatch<I, Inert<T>> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &I,
        _: I::Request,
        _: &Inert<T>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl<I: Resource + 'static> GlobalDispatch<I, Inert<()>> for Server
where
    Self: Dispatch<I, ()>,
{
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<I>,
        _: &Inert<()>,
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}
