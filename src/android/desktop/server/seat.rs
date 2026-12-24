//! Key and pointer events of Linux apps.

use std::os::fd::AsFd;

use egui::{emath::TSTransform, vec2, CursorIcon, Pos2, Vec2};
use wayland_protocols::{
    wp::{
        cursor_shape::v1::server::{
            wp_cursor_shape_device_v1::{self, Shape, WpCursorShapeDeviceV1},
            wp_cursor_shape_manager_v1::{self, WpCursorShapeManagerV1},
        },
        pointer_constraints::zv1::server::{
            zwp_locked_pointer_v1::ZwpLockedPointerV1,
            zwp_pointer_constraints_v1::{self, ZwpPointerConstraintsV1},
        },
        relative_pointer::zv1::server::{
            zwp_relative_pointer_manager_v1::{self, ZwpRelativePointerManagerV1},
            zwp_relative_pointer_v1::ZwpRelativePointerV1,
        },
    },
    xdg::xdg_output::zv1::server::zxdg_output_v1::ZxdgOutputV1,
};
use wayland_server::{
    backend::ObjectId,
    protocol::{
        wl_keyboard::{KeyState, KeymapFormat, WlKeyboard},
        wl_output::WlOutput,
        wl_pointer::{self, Axis, AxisSource, ButtonState, WlPointer},
        wl_seat::{self, Capability, WlSeat},
        wl_surface::WlSurface,
    },
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use super::{Inert, Server};
use crate::android::desktop::{
    keys::{Keyboard, SUPER},
    settings::Settings,
    windows::Content,
};

/// Points a wheel notch scrolls, as libinput reports for a mouse wheel.
const WHEEL_STEP: f32 = 15.0;

#[derive(Clone, PartialEq)]
pub enum Cursor {
    Icon(CursorIcon),
    /// A picture of the client's, and which point of it is the tip.
    Picture(WlSurface, Vec2),
    Hidden,
}

impl Cursor {
    pub(super) fn of(surface: Option<WlSurface>, x: i32, y: i32) -> Self {
        let tip = vec2(x as f32, y as f32);
        surface.map_or(Self::Hidden, |it| Self::Picture(it, tip))
    }
}

pub struct Seat {
    pub outputs: Vec<WlOutput>,
    pub xdg_outputs: Vec<ZxdgOutputV1>,
    pointers: Vec<WlPointer>,
    relative_pointers: Vec<ZwpRelativePointerV1>,
    keyboards: Vec<WlKeyboard>,
    pub keyboard: Keyboard,
    /// See `Settings::repeat`.
    pub repeat: (i32, i32),
    pub pointer: Pos2,
    /// Where a Linux app was pressed, if the windows weren't moved up, until it tells where that put
    /// the text cursor.
    pub pressed: Option<Pos2>,
    /// The surface under the pointer, and where it is on the screen.
    pub hovered: Option<(WlSurface, TSTransform)>,
    /// Asked to keep the pointer still while over this surface, as games do.
    lock: Option<(WlSurface, ZwpLockedPointerV1)>,
    pub cursor: Cursor,
    pub buttons: Vec<u32>,
    pub keys: Vec<u32>,
    /// Those of them that belong to a shortcut. Apps don't hear of them.
    pub held_back: Vec<u32>,
    pub(super) keyboard_focus: Option<WlSurface>,
}

/// Those of the client the surface belongs to.
pub(super) fn of<'a, R: Resource>(
    all: &'a [R],
    surface: &WlSurface,
) -> impl Iterator<Item = &'a R> {
    let id = surface.id();
    all.iter().filter(move |it| it.id().same_client_as(&id))
}

impl Seat {
    pub fn new(settings: &Settings) -> Self {
        Self {
            outputs: Vec::new(),
            xdg_outputs: Vec::new(),
            pointers: Vec::new(),
            relative_pointers: Vec::new(),
            keyboards: Vec::new(),
            keyboard: Keyboard::new(settings.layout()),
            repeat: settings.repeat,
            pointer: Pos2::ZERO,
            pressed: None,
            hovered: None,
            lock: None,
            cursor: Cursor::Icon(CursorIcon::Default),
            buttons: Vec::new(),
            keys: Vec::new(),
            held_back: Vec::new(),
            keyboard_focus: None,
        }
    }

    pub fn is_locked(&self) -> bool {
        match (&self.lock, &self.hovered) {
            (Some((over, lock)), Some((surface, _))) => over == surface && lock.is_alive(),
            _ => false,
        }
    }
}

impl Server {
    /// The pointer is over this surface now, or over none.
    pub fn hover(&mut self, surface: Option<(WlSurface, TSTransform)>) {
        let tool = surface.as_ref().and_then(|(it, _)| self.tool_for(it));
        let same = match (&surface, &self.seat.hovered) {
            (Some((new, _)), Some((old, _))) => new == old && tool == self.pens.near,
            (None, None) => true,
            _ => false,
        };
        let had_pen = !same && self.leave_pen();
        let old = std::mem::replace(&mut self.seat.hovered, surface);
        if same {
            return;
        }
        let serial = self.serial();
        let seat = &mut self.seat;
        if let Some((old, _)) = old {
            for pointer in of(&seat.pointers, &old).filter(|_| !had_pen) {
                pointer.leave(serial, &old);
                frame(pointer);
            }
            if let Some((_, lock)) = seat.lock.as_ref().filter(|(it, _)| *it == old) {
                lock.unlocked();
            }
        }
        seat.cursor = Cursor::Icon(CursorIcon::Default);
        if let Some((new, _)) = &seat.hovered {
            if tool.is_none() {
                seat.pointers.iter().for_each(|it| seat.enter(it, serial));
            }
            if let Some((_, lock)) = seat.lock.as_ref().filter(|(it, _)| it == new) {
                lock.locked();
            }
        }
        if let Some(tool) = tool {
            self.enter_pen(tool);
        }
    }

    /// Tell the surface under it that the pointer moved.
    pub fn send_motion(&mut self, by: Vec2) {
        if self.pens.near.is_some() {
            return self.move_pen();
        }
        let time = self.time();
        let seat = &self.seat;
        let Some((surface, place)) = &seat.hovered else {
            return;
        };
        let by = by / place.scaling;
        let (dx, dy) = (by.x as f64, by.y as f64);
        for relative in of(&seat.relative_pointers, surface) {
            let time = time as u64 * 1000;
            relative.relative_motion((time >> 32) as u32, time as u32, dx, dy, dx, dy);
        }
        let at = place.inverse() * seat.pointer;
        for pointer in of(&seat.pointers, surface) {
            if !seat.is_locked() {
                pointer.motion(time, at.x as f64, at.y as f64);
            }
            frame(pointer);
        }
    }

    pub fn send_button(&mut self, button: u32, pressed: bool) {
        let (serial, time) = (self.serial(), self.time());
        let Some((surface, _)) = self.seat.hovered.clone() else {
            return;
        };
        let state = if pressed {
            self.seat.pressed = Some(self.seat.pointer + vec2(0.0, self.pan));
            ButtonState::Pressed
        } else {
            ButtonState::Released
        };
        if self.pens.near.is_some() {
            self.press_pen(button, pressed);
        } else {
            for pointer in of(&self.seat.pointers, &surface) {
                pointer.button(serial, time, button, state);
                frame(pointer);
            }
        }
        if pressed {
            self.ping(&surface);
        }
    }

    /// Scroll by this many notches of a wheel or points of fingers, positive right and down. Zero
    /// once the fingers are lifted, for the app to let the content glide on.
    pub fn send_scroll(&mut self, source: AxisSource, by: Vec2) {
        let time = self.time();
        let Some((surface, place)) = &self.seat.hovered else {
            return;
        };
        for pointer in of(&self.seat.pointers, surface) {
            if pointer.version() >= 5 {
                pointer.axis_source(source);
            }
            for (axis, value) in [(Axis::HorizontalScroll, by.x), (Axis::VerticalScroll, by.y)] {
                if source == AxisSource::Wheel && value != 0.0 {
                    if pointer.version() >= 8 {
                        pointer.axis_value120(axis, (value * 120.0) as i32);
                    } else if pointer.version() >= 5 && value.abs() >= 1.0 {
                        pointer.axis_discrete(axis, value as i32);
                    }
                    pointer.axis(time, axis, (value * WHEEL_STEP) as f64);
                } else if value != 0.0 {
                    pointer.axis(time, axis, (value / place.scaling) as f64);
                } else if by == Vec2::ZERO && pointer.version() >= 5 {
                    pointer.axis_stop(time, axis);
                }
            }
            frame(pointer);
        }
    }

    /// Give the keys to the open menu or the focused window.
    pub fn focus_keyboard(&mut self) {
        let menu = self.popups.iter().rev().find(|it| it.grabs);
        let window = self.focused_window().map(|it| &it.content);
        let surface = match (menu, window) {
            (Some(menu), _) => Some(menu.surface.clone()),
            (None, Some(Content::Client(client))) => Some(client.surface.clone()),
            _ => None,
        };
        if surface == self.seat.keyboard_focus {
            return;
        }
        let serial = self.serial();
        let seat = &mut self.seat;
        if let Some(old) = std::mem::replace(&mut seat.keyboard_focus, surface) {
            of(&seat.keyboards, &old).for_each(|it| it.leave(serial, &old));
            self.leave_text(&old);
        }
        if let Some(new) = &self.seat.keyboard_focus {
            let keyboards = self.seat.keyboards.iter();
            keyboards.for_each(|it| self.seat.enter_keyboard(it, serial));
            // GTK 3 ignores selected text that it is offered before it has the keys.
            self.offer_selection(new);
            self.enter_text(new);
        }
    }

    pub fn send_key(&mut self, scancode: u32, pressed: bool) {
        let (serial, time) = (self.serial(), self.time());
        let Some(focus) = &self.seat.keyboard_focus else {
            return;
        };
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        for keyboard in of(&self.seat.keyboards, focus) {
            keyboard.key(serial, time, scancode, state);
        }
        if pressed {
            self.ping(&focus.clone());
        }
    }

    pub fn send_modifiers(&mut self) {
        let serial = self.serial();
        if let Some(focus) = &self.seat.keyboard_focus {
            for keyboard in of(&self.seat.keyboards, focus) {
                self.seat.modifiers(keyboard, serial);
            }
        }
    }

    /// Tell the apps what the user changed about the keyboard.
    pub fn follow(&mut self, settings: &Settings) {
        let seat = &mut self.seat;
        if std::mem::replace(&mut seat.repeat, settings.repeat) != settings.repeat {
            seat.keyboards.iter().for_each(|it| seat.send_repeat(it));
        }
        if seat.keyboard.layout != settings.layout() {
            seat.keyboard = seat.keyboard.with_layout(settings.layout(), &seat.keys);
            seat.keyboards.iter().for_each(|it| seat.send_keymap(it));
            self.send_modifiers();
        }
    }

    pub(super) fn forget_pointer(&mut self, surface: &WlSurface) {
        if matches!(&self.seat.hovered, Some((it, _)) if it == surface) {
            self.leave_pen();
        }
        let seat = &mut self.seat;
        seat.hovered.take_if(|(it, _)| it == surface);
        seat.lock.take_if(|(it, _)| it == surface);
        seat.keyboard_focus.take_if(|it| it == surface);
        if matches!(&seat.cursor, Cursor::Picture(it, _) if it == surface) {
            seat.cursor = Cursor::Icon(CursorIcon::Default);
        }
    }

    pub(super) fn set_cursor(&mut self, pointer: &ObjectId, cursor: Cursor) {
        let hovered = self.seat.hovered.as_ref();
        if hovered.is_some_and(|(it, _)| it.id().same_client_as(pointer)) {
            self.seat.cursor = cursor;
            self.mark_stale(None);
        }
    }
}

impl Seat {
    /// If the pointer is over a surface of the same client.
    fn enter(&self, pointer: &WlPointer, serial: u32) {
        let hovered = self.hovered.as_ref();
        let ours = hovered.filter(|(it, _)| it.id().same_client_as(&pointer.id()));
        if let Some((surface, place)) = ours {
            let at = place.inverse() * self.pointer;
            pointer.enter(serial, surface, at.x as f64, at.y as f64);
            frame(pointer);
        }
    }

    pub fn holds_super(&self) -> bool {
        self.keys.iter().any(|it| SUPER.contains(it))
    }

    /// The keys that apps know of.
    pub fn held(&self) -> impl Iterator<Item = u32> + '_ {
        let keys = self.keys.iter().copied();
        keys.filter(|it| !self.held_back.contains(it))
    }

    /// If a surface of the same client has the keys.
    fn enter_keyboard(&self, keyboard: &WlKeyboard, serial: u32) {
        let focus = self.keyboard_focus.as_ref();
        if let Some(focus) = focus.filter(|it| it.id().same_client_as(&keyboard.id())) {
            let keys = self.held().flat_map(u32::to_ne_bytes);
            keyboard.enter(serial, focus, keys.collect());
            self.modifiers(keyboard, serial);
        }
    }

    fn modifiers(&self, keyboard: &WlKeyboard, serial: u32) {
        let active = &self.keyboard.active;
        keyboard.modifiers(
            serial,
            active.mods_pressed.0,
            active.mods_latched.0,
            active.mods_locked.0,
            active.group.0,
        );
    }

    fn send_repeat(&self, keyboard: &WlKeyboard) {
        if keyboard.version() >= 4 {
            let (delay, rate) = self.repeat;
            keyboard.repeat_info(rate, delay);
        }
    }

    fn send_keymap(&self, keyboard: &WlKeyboard) {
        if let Some((file, size)) = &self.keyboard.keymap {
            keyboard.keymap(KeymapFormat::XkbV1, file.as_fd(), *size);
        }
    }
}

fn frame(pointer: &WlPointer) {
    if pointer.version() >= 5 {
        pointer.frame();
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
        // Fingers move the pointer: many Linux apps don't understand touches.
        seat.capabilities(Capability::Pointer | Capability::Keyboard);
        if seat.version() >= 2 {
            seat.name("seat0".into());
        }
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
        let seat = &mut server.seat;
        match request {
            wl_seat::Request::GetPointer { id } => {
                let pointer = init.init(id, ());
                if server.pens.near.is_none() {
                    seat.enter(&pointer, serial);
                }
                seat.pointers.retain(|it| it.is_alive());
                seat.pointers.push(pointer);
            }
            wl_seat::Request::GetKeyboard { id } => {
                let keyboard = init.init(id, Inert(()));
                seat.send_keymap(&keyboard);
                seat.send_repeat(&keyboard);
                seat.enter_keyboard(&keyboard, serial);
                seat.keyboards.retain(|it| it.is_alive());
                seat.keyboards.push(keyboard);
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
            server.set_cursor(&pointer.id(), Cursor::of(surface, hotspot_x, hotspot_y));
        }
    }
}

impl Dispatch<WpCursorShapeManagerV1, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WpCursorShapeManagerV1,
        request: wp_cursor_shape_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use wp_cursor_shape_manager_v1::Request;
        match request {
            Request::GetPointer {
                cursor_shape_device,
                pointer,
            } => init.init(cursor_shape_device, pointer.id()),
            Request::GetTabletToolV2 {
                cursor_shape_device,
                tablet_tool,
            } => init.init(cursor_shape_device, tablet_tool.id()),
            _ => return,
        };
    }
}

/// For a pointer or a pen.
impl Dispatch<WpCursorShapeDeviceV1, ObjectId> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &WpCursorShapeDeviceV1,
        request: wp_cursor_shape_device_v1::Request,
        pointer: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let wp_cursor_shape_device_v1::Request::SetShape {
            shape: WEnum::Value(shape),
            ..
        } = request
        {
            server.set_cursor(pointer, Cursor::Icon(icon(shape)));
        }
    }
}

fn icon(shape: Shape) -> CursorIcon {
    match shape {
        Shape::Pointer => CursorIcon::PointingHand,
        Shape::Help => CursorIcon::Help,
        Shape::Progress => CursorIcon::Progress,
        Shape::Wait => CursorIcon::Wait,
        Shape::Crosshair | Shape::Cell => CursorIcon::Crosshair,
        Shape::Text => CursorIcon::Text,
        Shape::VerticalText => CursorIcon::VerticalText,
        Shape::Move | Shape::AllScroll => CursorIcon::Move,
        Shape::NoDrop | Shape::NotAllowed => CursorIcon::NotAllowed,
        Shape::Grab => CursorIcon::Grab,
        Shape::Grabbing => CursorIcon::Grabbing,
        Shape::EResize | Shape::WResize | Shape::EwResize | Shape::ColResize => {
            CursorIcon::ResizeHorizontal
        }
        Shape::NResize | Shape::SResize | Shape::NsResize | Shape::RowResize => {
            CursorIcon::ResizeVertical
        }
        Shape::NeResize | Shape::SwResize | Shape::NeswResize => CursorIcon::ResizeNeSw,
        Shape::NwResize | Shape::SeResize | Shape::NwseResize => CursorIcon::ResizeNwSe,
        _ => CursorIcon::Default,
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
            let relative = &mut server.seat.relative_pointers;
            relative.retain(|it| it.is_alive());
            relative.push(init.init(id, Inert(())));
        }
    }
}

impl Dispatch<ZwpPointerConstraintsV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &ZwpPointerConstraintsV1,
        request: zwp_pointer_constraints_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwp_pointer_constraints_v1::Request::LockPointer { id, surface, .. } => {
                let lock = init.init(id, Inert(()));
                server.seat.lock = Some((surface, lock.clone()));
                if server.seat.is_locked() {
                    lock.locked();
                }
            }
            zwp_pointer_constraints_v1::Request::ConfinePointer { id, .. } => {
                init.init(id, Inert(()));
            }
            _ => {}
        }
    }
}
