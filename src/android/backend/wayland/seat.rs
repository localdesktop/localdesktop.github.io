//! Key and pointer events. All of them go to the window that is shown.

use std::{fs::File, os::fd::AsFd};

use wayland_protocols::wp::relative_pointer::zv1::server::zwp_relative_pointer_manager_v1::{
    self, ZwpRelativePointerManagerV1,
};
use wayland_server::{
    protocol::{
        wl_keyboard::{KeyState, KeymapFormat, WlKeyboard},
        wl_pointer::{self, Axis, AxisSource, ButtonState, WlPointer},
        wl_seat::{self, Capability, WlSeat},
        wl_surface::WlSurface,
    },
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use super::server::{Inert, Server};

/// Pixels a wheel notch scrolls, as libinput reports for a mouse wheel.
const WHEEL_STEP: f64 = 15.0;

const CAPS_LOCK: u32 = 1 << 1;
const NUM_LOCK: u32 = 1 << 4;

/// The bit of a modifier key, the same in every keymap.
fn modifier(scancode: u32) -> u32 {
    match scancode {
        42 | 54 => 1 << 0,   // Shift
        58 => CAPS_LOCK,     //
        29 | 97 => 1 << 2,   // Ctrl
        56 | 100 => 1 << 3,  // Alt
        69 => NUM_LOCK,      //
        125 | 126 => 1 << 6, // Super
        _ => 0,
    }
}

/// Those of the client that has the input.
fn of<'a, R: Resource>(all: &'a [R], focus: &WlSurface) -> impl Iterator<Item = &'a R> {
    let id = focus.id();
    all.iter().filter(move |it| it.id().same_client_as(&id))
}

impl Server {
    /// Show the last window with a picture, and give it the input.
    pub(super) fn refocus(&mut self) {
        let shown = self.windows.iter().rev().find(|window| {
            let surface = self.surfaces.get(&window.surface.id());
            surface.is_some_and(|surface| surface.buffer().is_some())
        });
        let focus = shown.map(|window| window.surface.clone());
        if focus == self.focus {
            return;
        }
        let (leave, enter) = (self.serial(), self.serial());
        if let Some(old) = std::mem::replace(&mut self.focus, focus) {
            of(&self.pointers, &old).for_each(|pointer| pointer.leave(leave, &old));
            of(&self.keyboards, &old).for_each(|keyboard| keyboard.leave(leave, &old));
        }
        self.cursor = None;
        if let Some(focus) = &self.focus {
            of(&self.pointers, focus).for_each(|pointer| self.enter_pointer(pointer, enter));
            of(&self.keyboards, focus).for_each(|keyboard| self.enter_keyboard(keyboard, enter));
        }
        self.redraw();
    }

    fn enter_pointer(&self, pointer: &WlPointer, serial: u32) {
        if let Some(focus) = self
            .focus
            .as_ref()
            .filter(|it| it.id().same_client_as(&pointer.id()))
        {
            pointer.enter(serial, focus, self.pointer.0, self.pointer.1);
            pointer.frame();
        }
    }

    fn enter_keyboard(&self, keyboard: &WlKeyboard, serial: u32) {
        if let Some(focus) = self
            .focus
            .as_ref()
            .filter(|it| it.id().same_client_as(&keyboard.id()))
        {
            let keys = self.keys.iter().flat_map(|key| key.to_ne_bytes());
            keyboard.enter(serial, focus, keys.collect());
            keyboard.modifiers(serial, self.held_modifiers(), 0, self.locked_modifiers, 0);
        }
    }

    fn held_modifiers(&self) -> u32 {
        self.keys.iter().fold(0, |held, key| held | modifier(*key))
    }

    pub fn key(&mut self, scancode: u32, pressed: bool) {
        let before = (self.held_modifiers(), self.locked_modifiers);
        self.keys.retain(|held| *held != scancode);
        if pressed {
            self.keys.push(scancode);
            self.locked_modifiers ^= modifier(scancode) & (CAPS_LOCK | NUM_LOCK);
        }
        let (held, locked) = (self.held_modifiers(), self.locked_modifiers);
        let (serial, time) = (self.serial(), self.time());
        let Some(focus) = &self.focus else { return };
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        for keyboard in of(&self.keyboards, focus) {
            keyboard.key(serial, time, scancode, state);
            if (held, locked) != before {
                keyboard.modifiers(serial, held, 0, locked, 0);
            }
        }
    }

    /// Where the pointer is.
    pub fn pointer(&self) -> (f64, f64) {
        self.pointer
    }

    pub fn move_pointer(&mut self, x: f64, y: f64) {
        self.damage_cursor();
        let last = std::mem::replace(&mut self.pointer, (x, y));
        self.damage_cursor();
        let time = self.time();
        let Some(focus) = &self.focus else { return };
        // Xwayland sends scrolling through its relative pointer device, and motion through it too
        // only when it gets relative motion. Without it, X apps see the pointer switch devices
        // around every scroll and GTK drops the scroll. labwc moves its cursor by this too, in its
        // own scaled pixels, so the position comes last or the cursor would overshoot.
        let (dx, dy) = ((x - last.0) / self.scale, (y - last.1) / self.scale);
        for relative in of(&self.relative_pointers, focus) {
            let time = time as u64 * 1000;
            relative.relative_motion((time >> 32) as u32, time as u32, dx, dy, dx, dy);
        }
        for pointer in of(&self.pointers, focus) {
            pointer.motion(time, x, y);
            pointer.frame();
        }
    }

    pub fn button(&mut self, button: u32, pressed: bool) {
        self.buttons.retain(|held| *held != button);
        if pressed {
            self.buttons.push(button);
        }
        let (serial, time) = (self.serial(), self.time());
        let Some(focus) = &self.focus else { return };
        let state = if pressed {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        };
        for pointer in of(&self.pointers, focus) {
            pointer.button(serial, time, button, state);
            pointer.frame();
        }
    }

    pub fn held_buttons(&self) -> &[u32] {
        &self.buttons
    }

    pub fn release_all(&mut self) {
        for button in self.buttons.clone() {
            self.button(button, false);
        }
        for key in self.keys.clone() {
            self.key(key, false);
        }
    }

    /// Turn the wheel by this many notches, positive right and down.
    pub fn wheel(&mut self, x: f64, y: f64) {
        self.axes(AxisSource::Wheel, x, y);
    }

    /// Fingers scrolled by this many pixels.
    pub fn scroll(&mut self, x: f64, y: f64) {
        self.axes(AxisSource::Continuous, x, y);
    }

    fn axes(&mut self, source: AxisSource, x: f64, y: f64) {
        let time = self.time();
        let Some(focus) = &self.focus else { return };
        for pointer in of(&self.pointers, focus) {
            // wlroots looks at the source and the notches when the axis event comes, so that one
            // is last.
            pointer.axis_source(source);
            for (axis, value) in [(Axis::HorizontalScroll, x), (Axis::VerticalScroll, y)] {
                match source {
                    AxisSource::Wheel if value != 0.0 => {
                        if pointer.version() >= 8 {
                            pointer.axis_value120(axis, (value * 120.0) as i32);
                        } else if value.abs() >= 1.0 {
                            pointer.axis_discrete(axis, value as i32);
                        }
                        pointer.axis(time, axis, value * WHEEL_STEP);
                    }
                    AxisSource::Wheel => {}
                    _ if value == 0.0 => pointer.axis_stop(time, axis),
                    _ => pointer.axis(time, axis, value),
                }
            }
            pointer.frame();
        }
    }
}

impl GlobalDispatch<WlSeat, ()> for Server {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlSeat>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let seat = init.init(resource, ());
        if seat.version() < 5 {
            return seat.post_error(0u32, "Version 5 or later is needed");
        }
        seat.name("Local Desktop".into());
        // Touch events are never sent, but apps look at the capability.
        seat.capabilities(Capability::Pointer | Capability::Keyboard | Capability::Touch);
    }
}

impl Dispatch<WlSeat, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &WlSeat,
        request: wl_seat::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let serial = server.serial();
        match request {
            wl_seat::Request::GetPointer { id } => {
                let pointer = init.init(id, ());
                server.enter_pointer(&pointer, serial);
                server.pointers.retain(|it| it.is_alive());
                server.pointers.push(pointer);
            }
            wl_seat::Request::GetKeyboard { id } => {
                let keyboard = init.init(id, Inert(()));
                // wlroots ignores the keymap, and Xwayland's default is the us layout Android's
                // keys come in.
                match File::open("/dev/null") {
                    Ok(file) => keyboard.keymap(KeymapFormat::NoKeymap, file.as_fd(), 0),
                    Err(error) => log::error!("Failed to open /dev/null: {error}"),
                }
                keyboard.repeat_info(25, 600);
                server.enter_keyboard(&keyboard, serial);
                server.keyboards.retain(|it| it.is_alive());
                server.keyboards.push(keyboard);
            }
            wl_seat::Request::GetTouch { id } => {
                init.init(id, Inert(()));
            }
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        pointer: &WlPointer,
        request: wl_pointer::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let wl_pointer::Request::SetCursor {
            surface,
            hotspot_x,
            hotspot_y,
            ..
        } = request
        {
            let focus = server.focus.as_ref();
            if focus.is_some_and(|focus| focus.id().same_client_as(&pointer.id())) {
                server.damage_cursor();
                server.cursor = surface.map(|surface| (surface, (hotspot_x, hotspot_y)));
                server.damage_cursor();
            }
        }
    }
}

impl Dispatch<ZwpRelativePointerManagerV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &ZwpRelativePointerManagerV1,
        request: zwp_relative_pointer_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use zwp_relative_pointer_manager_v1::Request::GetRelativePointer;
        if let GetRelativePointer { id, .. } = request {
            server.relative_pointers.retain(|it| it.is_alive());
            server.relative_pointers.push(init.init(id, Inert(())));
        }
    }
}
