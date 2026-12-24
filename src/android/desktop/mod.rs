//! The desktop: shows the windows of Linux apps next to our own, and hands them the input.

pub mod android_apps;
mod apps;
mod cursor;
pub mod dbus;
mod entries;
mod frame_clock;
mod gestures;
pub mod gpu;
mod history;
mod keys;
mod menus;
mod pictures;
mod render;
mod server;
mod session;
pub mod settings;
pub mod shell;
pub mod system;
mod typing;
mod windows;

pub use apps::files::{for_android, receive};
pub use keys::scancode;
pub use server::{
    mime_types, paths, Content, CopiedPicture, Received, Selection, HTML, UDMABUF, URI_LIST,
};

use std::{
    os::fd::{AsFd, AsRawFd, BorrowedFd},
    ptr::null_mut,
    sync::{mpsc::Sender, Arc},
    time::{Duration, Instant},
};

use android_activity::AndroidApp;
use egui::{
    vec2, Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, TouchDeviceId, TouchId,
    TouchPhase, Vec2,
};
use ndk_sys::{
    ALooper_addFd, ALooper_forThread, ALooper_wake, ALOOPER_EVENT_INPUT, ALOOPER_POLL_CALLBACK,
};
use wayland_server::{
    protocol::{wl_pointer::AxisSource, wl_surface::WlSurface},
    Display, ListeningSocket, Resource,
};

use self::{
    cursor::Pointer,
    frame_clock::FrameClock,
    gestures::{Gesture, TouchMode, Touches},
    keys::{Keyboard, ESCAPE},
    render::Renderer,
    server::{Cursor, Drag, Program, Screen, Seat, Server, REPEAT},
    settings::Settings,
    shell::Shell,
    typing::Typing,
    windows::{Target, WindowId},
};
use crate::{
    android::{
        app::event_loop::{
            Touch, WindowEvent, BTN_EXTRA, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, BTN_SIDE,
        },
        clipboard,
        external_display::{self, PointerEvent},
        proot::{account, desktops},
        utils::ndk::{Look, BASELINE_DPI},
    },
    core::config,
};

/// Points the cursor of an external display moves per phone pixel the finger moves.
const TRACKPAD_SPEED: f32 = 1.5;
/// How far outside of a window its edges can be grabbed, by a mouse and by a finger.
const REACH: f32 = 7.0;
const TOUCH_REACH: f32 = 14.0;
/// Bytes of events that wait for an app.
const EVENTS: usize = 1 << 20;
/// How often apps that can't be seen may draw.
const HIDDEN_FRAME: Duration = Duration::from_secs(1);

/// What the pointer is over. It stays that way while a button is held.
#[derive(Clone, Copy, PartialEq)]
enum Over {
    Nothing,
    Shell,
    Client,
}

pub struct Desktop {
    pub android_app: AndroidApp,
    display: Display<Server>,
    listener: ListeningSocket,
    server: Server,
    shell: Shell,
    renderer: Renderer,
    frame_clock: FrameClock,
    /// How large the desktop was when it was drawn last.
    painted: Screen,
    /// Android waits for a frame, until this is gone.
    drawn: Option<Sender<()>>,
    /// A frame was already drawn for the upcoming refresh, so the next one waits for it.
    drawn_since_refresh: bool,
    hidden_frame_at: Instant,
    /// The desktop is on an external display, with the phone as its trackpad.
    trackpad: bool,
    over: Over,
    /// Where the mouse was last, even if the pointer didn't follow.
    mouse: Pos2,
    pointer: Pointer,
    touches: Touches,
    /// The fingers on something of ours. The first one is the pointer.
    shell_fingers: Vec<i32>,
    /// Where a button was pressed, until the pointer moves away from there, and which window had
    /// the keys before.
    tap: Option<(Pos2, Option<WindowId>)>,
    /// What the mouse holds (`MotionEvent.getButtonState()`).
    mouse_buttons: i32,
    /// With a real keyboard Android only shows a low toolbar, which stays. This is its height in
    /// pixels.
    toolbar: i32,
    /// The key that is held over something of ours, and when it repeats.
    repeat: Option<(u32, Instant)>,
    /// Something of ours has the keys.
    takes_keys: bool,
    typing: Typing,
}

impl Desktop {
    pub fn new(android_app: AndroidApp) -> Self {
        let display = Display::new().expect("Failed to create the Wayland display");
        // `XDG_RUNTIME_DIR`, where clients look for it.
        let uid = account::current().map_or(0, |it| it.uid);
        let is_guest = desktops::chosen().command.is_some();
        // Apps look for `wayland-0` without being told, but not all of another desktop are for us.
        let name = if is_guest {
            "localdesktop"
        } else {
            "wayland-0"
        };
        let socket = format!("{}/run/user/{uid}/{name}", config::arch_fs_root());
        let settings = Settings::load();
        let seat = Seat::new(Keyboard::new(settings.layout()));
        let waker = android_app.create_waker();
        // An app that is busy for a while would be disconnected once its events no longer fit.
        display.handle().set_default_max_buffer_size(EVENTS);
        let server = Server::new(display.handle(), seat, is_guest);
        Self {
            listener: ListeningSocket::bind_absolute(socket.into())
                .expect("Failed to open the Wayland socket"),
            server,
            display,
            shell: Shell::new(android_app.clone(), settings, move || waker.wake()),
            renderer: Renderer::new().expect("Failed to start the GPU"),
            frame_clock: FrameClock::default(),
            painted: Screen::default(),
            drawn: None,
            drawn_since_refresh: false,
            hidden_frame_at: Instant::now(),
            trackpad: false,
            over: Over::Nothing,
            mouse: Pos2::ZERO,
            pointer: Pointer::default(),
            touches: Touches::new(&android_app),
            shell_fingers: Vec::new(),
            tap: None,
            mouse_buttons: 0,
            toolbar: 0,
            repeat: None,
            takes_keys: false,
            typing: Typing::default(),
            android_app,
        }
    }

    /// Whether the desktop is on an external monitor, with the phone as its trackpad.
    pub fn is_trackpad(&self) -> bool {
        self.trackpad
    }

    pub fn handle(&mut self, event: WindowEvent) {
        match event {
            WindowEvent::Key { scancode, pressed } => self.key(scancode, pressed),
            WindowEvent::Back => {
                let ours = self.shell.takes_keys(&self.server) && !self.shell.in_terminal();
                if ours || self.shell.is_open() || !self.server.popups.is_empty() {
                    self.press_keys(&[ESCAPE]);
                }
            }
            WindowEvent::Pointer(event) => self.on_pointer(event),
            WindowEvent::PenLifted => self.tapped(self.over),
            WindowEvent::Resized => self.resize(),
            WindowEvent::Focused(true) => {}
            WindowEvent::Focused(false) => self.release_input(),
            WindowEvent::Touch(touch) => {
                self.shell.set_has_mouse(false);
                self.touch(touch);
            }
            WindowEvent::Touchpad(Touch { phase, id, at }) => {
                let gesture = self.touches.resolve(phase, id, at, true);
                if phase == TouchPhase::Start {
                    self.touches.mode = match id {
                        0 => TouchMode::Scroll,
                        _ => TouchMode::Pinch,
                    };
                }
                if let Some(gesture) = gesture {
                    self.gesture(gesture);
                }
            }
        }
    }

    /// The phone's window is there to draw to.
    pub fn resume(&mut self) {
        self.on_external_display();
        session::start(&self.android_app, self.server.screen.scale);
    }

    /// Size the desktop to the external display or to the phone's window, and draw it again.
    pub fn resize(&mut self) {
        let look = Look::read(&self.android_app);
        self.shell.shared.settings.android_is_dark = look.is_dark;
        self.shell.shared.settings.android_accent = look.accent;
        let external = external_display::with_surface(|surface| {
            surface.map(|surface| (surface.size, surface.density_dpi))
        });
        let window = || {
            let window = self.android_app.native_window()?;
            let size = (window.width(), window.height());
            Some((size, look.density_dpi))
        };
        if let Some((size, density_dpi)) = external.or_else(window) {
            // As large as Android's own apps, unless that leaves too little room for windows.
            let density = density_dpi as f32 / BASELINE_DPI as f32 * look.font_scale;
            let fits = density.min(size.0.min(size.1) as f32 / 480.0);
            let extra = self.shell.shared.settings.extra_scale;
            // In quarters: many apps can't draw sharply in between.
            let scale = ((fits + extra) * 4.0).round() / 4.0;
            let scale = scale.max(0.75);
            let resized = self.server.resize(Screen {
                width: size.0,
                height: (size.1 - self.toolbar).max(1),
                scale,
            });
            self.shell.measure(&mut self.server);
            self.server.arrange(resized);
        }
        self.redraw();
    }

    /// Draw to the external display if one is connected, otherwise back to the phone's screen.
    pub fn on_external_display(&mut self) {
        let connected = external_display::with_surface(|surface| surface.is_some());
        let switched = connected != self.trackpad;
        // What was held can't be released from the other screen.
        self.trackpad = false;
        self.release_input();
        self.trackpad = connected;
        let phone = self.android_app.native_window();
        if connected {
            // Android's keyboard covers nothing there.
            (self.shell.keyboard, self.toolbar) = (0.0, 0);
            // The phone's screen is a blank trackpad; `TrackpadControls` draws its outline on top.
            if let Some(phone) = &phone {
                self.renderer.show_on(Some(phone));
                self.renderer.paint(Screen::default(), &[], None);
            }
            external_display::with_surface(|surface| {
                self.renderer.show_on(surface.map(|it| &it.window));
            });
        } else {
            self.renderer.show_on(phone.as_ref());
        }
        self.resize();
        if connected && switched {
            self.move_to(self.server.screen.rect().center());
        }
    }

    /// The phone's window is about to go away.
    pub fn suspend(&mut self) {
        self.release_input();
        if !self.trackpad {
            self.renderer.show_on(None);
        }
    }

    /// Android wants a new frame, and waits for it if it can be seen on the phone.
    pub fn draw_for(&mut self, drawn: Sender<()>) {
        self.drawn = Some(drawn).filter(|_| !self.trackpad);
        self.resize();
    }

    /// Draw a frame even if nothing changed.
    pub fn redraw(&mut self) {
        self.shell.repaint();
        self.server.stale_pictures = true;
        self.drawn_since_refresh = false;
    }

    /// A mouse or a pen: it moves the cursor, and its buttons and wheel go straight to the desktop.
    fn on_pointer(&mut self, event: PointerEvent) {
        self.shell.set_has_mouse(true);
        let at = event.at;
        if event.relative {
            // Mouse counts, scaled up on monitors larger than 1080p so crossing them is no chore.
            let speed = (self.server.screen.width as f32 / 1920.0).max(1.0);
            self.move_by(at * speed / self.server.screen.scale);
        } else {
            self.move_to(at.to_pos2() / self.server.screen.scale);
        }

        // `MotionEvent.BUTTON_PRIMARY` and those that follow.
        let buttons = [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE, BTN_SIDE, BTN_EXTRA];
        for (index, button) in buttons.into_iter().enumerate() {
            let mask = 1 << index;
            if (self.mouse_buttons ^ event.buttons) & mask != 0 {
                self.button(button, event.buttons & mask != 0);
            }
        }
        self.mouse_buttons = event.buttons;

        // Android scrolls up with positive values, Wayland down.
        let by = vec2(event.scroll.x, -event.scroll.y);
        if by != Vec2::ZERO {
            self.scroll(AxisSource::Wheel, by);
        }
    }

    fn move_to(&mut self, at: Pos2) {
        let by = at - std::mem::replace(&mut self.mouse, at);
        self.move_pointer(at, by);
    }

    fn move_by(&mut self, by: Vec2) {
        self.move_pointer(self.server.seat.pointer + by, by);
    }

    fn move_pointer(&mut self, to: Pos2, by: Vec2) {
        if self.server.seat.is_locked() {
            return self.server.send_motion(by);
        }
        let screen = self.server.screen.rect();
        if !self.trackpad && !screen.contains(to) {
            if let Some((what, mime_type)) = self.server.hand_over() {
                clipboard::drag(&self.android_app, &what, mime_type);
            }
        }
        let last = screen.max - Vec2::splat(1.0 / self.server.screen.scale);
        self.server.seat.pointer = to.clamp(screen.min, last);
        let slop = self.touches.slop / self.server.screen.scale;
        self.tap.take_if(|(it, _)| it.distance(to) > slop);
        self.over = self.hover();
        self.moved(by);
        // We draw it there.
        self.server.stale_pictures |= self.trackpad;
    }

    /// Tell what is under the pointer that it moved.
    fn moved(&mut self, by: Vec2) {
        if self.server.grab.is_some() {
            self.server.drag();
        }
        match self.over {
            Over::Client => self.server.send_motion(by),
            Over::Shell => {
                let at = self.server.seat.pointer;
                self.shell.events.push(Event::PointerMoved(at));
            }
            Over::Nothing => {}
        }
    }

    fn target(&self, reach: f32) -> Target {
        let at = self.server.seat.pointer;
        if self.shell.covers(at) {
            Target::Nothing
        } else {
            self.server.target_at(at, reach)
        }
    }

    fn reach(&self) -> f32 {
        if self.shell_fingers.is_empty() {
            REACH
        } else {
            TOUCH_REACH
        }
    }

    /// Find out what is under the pointer.
    fn hover(&mut self) -> Over {
        if self.server.data.drag.as_ref().is_some_and(Drag::is_held) {
            self.server.drag_over(self.target(0.0));
            return self.over;
        }
        if self.server.grab.is_some() && self.over == Over::Client {
            // It asked us to move or resize its window, so it gets nothing until that is over.
            self.server.hover(None);
            return self.over;
        }
        if !self.server.seat.buttons.is_empty() {
            return self.over;
        }
        let (over, surface) = match self.target(self.reach()) {
            Target::Client(_, surface, place) => (Over::Client, Some((surface, place))),
            _ => (Over::Shell, None),
        };
        self.server.hover(surface);
        if over == Over::Client && self.over == Over::Shell {
            self.shell.events.push(Event::PointerGone);
        }
        over
    }

    /// Windows moved, opened or closed under the pointer.
    fn hover_again(&mut self) {
        if self.over != Over::Nothing && self.server.seat.buttons.is_empty() {
            let before = (self.over, self.server.seat.hovered.clone());
            self.over = self.hover();
            // An app that draws whenever the pointer moves would never come to rest.
            if before != (self.over, self.server.seat.hovered.clone()) {
                self.moved(Vec2::ZERO);
            }
        }
    }

    fn button(&mut self, button: u32, pressed: bool) {
        let held = &mut self.server.seat.buttons;
        if held.contains(&button) == pressed {
            return;
        }
        if pressed {
            held.push(button);
            // One that nobody took, or that an app never handed over.
            self.server.end_drag(false);
            self.tap = Some((self.server.seat.pointer, self.server.focus));
            self.typing.clicked = true;
            self.shell.press();
        } else {
            held.retain(|it| *it != button);
        }
        if pressed && self.server.seat.buttons.len() == 1 {
            self.press_window();
        }
        let grabbed = !pressed && self.server.grab.is_some();
        if grabbed {
            self.server.drop_grab();
        }
        if !pressed && self.server.data.drag.is_some() {
            self.server.drop_dragged();
        }
        match self.over {
            Over::Client if !grabbed => self.server.send_button(button, pressed),
            Over::Shell => {
                if button == BTN_MIDDLE && pressed {
                    self.paste_primary();
                }
                let button = match button {
                    BTN_RIGHT => egui::PointerButton::Secondary,
                    BTN_MIDDLE => egui::PointerButton::Middle,
                    BTN_SIDE => egui::PointerButton::Extra1,
                    BTN_EXTRA => egui::PointerButton::Extra2,
                    _ => egui::PointerButton::Primary,
                };
                self.shell.events.push(Event::PointerButton {
                    pos: self.server.seat.pointer,
                    button,
                    pressed,
                    modifiers: self.server.seat.keyboard.modifiers(),
                });
            }
            _ => {}
        }
        self.hover_again();
    }

    /// A click brings a window to the front, and closes menus it isn't on.
    fn press_window(&mut self) {
        let window = match self.target(self.reach()) {
            Target::Client(window, surface, _) => {
                self.server.close_popups(Some(&surface));
                egui::Popup::close_all(&self.shell.ctx);
                window
            }
            Target::Frame(window) => {
                self.server.close_popups(None);
                window
            }
            Target::Nothing => return self.server.close_popups(None),
        };
        if self.server.focus != Some(window) {
            self.server.raise(window);
        }
    }

    fn click(&mut self, button: u32) {
        self.button(button, true);
        self.button(button, false);
    }

    fn touch(&mut self, Touch { phase, id, at }: Touch) {
        if !self.trackpad {
            let at = at / self.server.screen.scale;
            if phase == TouchPhase::Start && !self.shell_fingers.is_empty() {
                self.shell_fingers.push(id);
            } else if phase == TouchPhase::Start && self.touches.is_empty() {
                self.server.seat.pointer = at;
                let ours = match self.target(TOUCH_REACH) {
                    Target::Client(id, surface, _) => self.server.is_handle(id, &surface, at),
                    _ => true,
                };
                if ours {
                    self.shell_fingers.push(id);
                }
            }
            if self.shell_fingers.contains(&id) {
                return self.touch_shell(phase, id, at);
            }
        }
        if let Some(gesture) = self.touches.resolve(phase, id, at, self.trackpad) {
            self.gesture(gesture);
        }
    }

    /// Our own parts of the desktop know what to do with fingers.
    fn touch_shell(&mut self, phase: TouchPhase, id: i32, at: Pos2) {
        let is_pointer = self.shell_fingers.first() == Some(&id);
        self.shell.events.push(Event::Touch {
            device_id: TouchDeviceId(0),
            id: TouchId::from(id),
            phase,
            pos: at,
            force: None,
        });
        if is_pointer {
            self.move_to(at);
            match phase {
                TouchPhase::Start => self.button(BTN_LEFT, true),
                TouchPhase::Move => {}
                TouchPhase::End | TouchPhase::Cancel => {
                    if phase == TouchPhase::Cancel {
                        self.server.cancel_drag();
                        self.shell.events.push(Event::PointerGone);
                    }
                    let over = self.over;
                    self.button(BTN_LEFT, false);
                    if phase == TouchPhase::End {
                        self.tapped(over);
                    }
                    // Nothing hovers over it anymore.
                    self.shell.events.push(Event::PointerGone);
                    self.server.hover(None);
                    self.over = Over::Nothing;
                }
            }
        }
        if matches!(phase, TouchPhase::End | TouchPhase::Cancel) {
            self.shell_fingers.retain(|it| *it != id);
        }
    }

    fn gesture(&mut self, gesture: Gesture) {
        let scale = self.server.screen.scale;
        let trackpad = self.trackpad;
        match gesture {
            // Which button (if any) this presses is only known once the finger moves, lifts, or
            // sits still long enough to be a long press.
            Gesture::Down(at) => self.move_to(at / scale),
            Gesture::Drag(at) => {
                self.button(BTN_LEFT, true);
                self.move_to(at / scale);
            }
            Gesture::Motion(by) => {
                if self.touches.mode == TouchMode::Drag {
                    self.button(BTN_LEFT, true);
                }
                self.move_by(by * TRACKPAD_SPEED / scale);
            }
            Gesture::Scroll(by) => {
                // A second finger can turn a drag into a scroll.
                self.interrupt();
                // The content follows the finger, the way Android does.
                self.scroll(AxisSource::Finger, -by / scale);
            }
            Gesture::Pinch(by) => {
                self.interrupt();
                match self.over {
                    Over::Client => self.server.send_pinch(by),
                    Over::Shell => self.shell.events.push(Event::Zoom(by)),
                    Over::Nothing => {}
                }
            }
            Gesture::Up { mode, at, fingers } => {
                if self.server.seat.buttons.contains(&BTN_LEFT) {
                    if !trackpad {
                        self.move_to(at / scale);
                    }
                    return self.button(BTN_LEFT, false);
                }
                match (mode, fingers) {
                    (TouchMode::Undecided, 1) => {
                        let over = self.over;
                        self.click(BTN_LEFT);
                        self.tapped(over);
                    }
                    // Held still, then lifted without moving: a context menu, as on Android.
                    (TouchMode::Undecided, 2) | (TouchMode::LongPress, _) => self.click(BTN_RIGHT),
                    (TouchMode::Undecided, _) => self.click(BTN_MIDDLE),
                    (TouchMode::Scroll, _) => {
                        self.server.send_scroll(AxisSource::Finger, Vec2::ZERO);
                    }
                    (TouchMode::Pinch, _) => self.server.end_pinch(),
                    _ => {}
                }
            }
            Gesture::Cancel => {
                self.server.end_pinch();
                self.interrupt();
            }
        }
    }

    /// Let go of the button, but don't drop what is dragged.
    fn interrupt(&mut self) {
        self.server.cancel_drag();
        self.button(BTN_LEFT, false);
    }

    /// See `Server::send_scroll`.
    fn scroll(&mut self, source: AxisSource, by: Vec2) {
        let (unit, device) = match source {
            AxisSource::Wheel => (MouseWheelUnit::Line, MouseWheelSource::Wheel),
            _ => (MouseWheelUnit::Point, MouseWheelSource::Trackpad),
        };
        match self.over {
            Over::Client => self.server.send_scroll(source, by),
            Over::Shell => self.shell.events.push(Event::MouseWheel {
                unit,
                delta: -by,
                phase: TouchPhase::Move,
                source: device,
                modifiers: self.server.seat.keyboard.modifiers(),
            }),
            Over::Nothing => {}
        }
    }

    /// Arm the long press once the finger has stayed put for `ViewConfiguration`'s timeout.
    ///
    /// No button is sent here: moving afterwards starts a drag with the left button held, lifting
    /// instead fires a right click.
    fn poll_long_press(&mut self) {
        let Some((at, _)) = self
            .touches
            .long_press_at()
            .filter(|(_, time)| *time <= Instant::now())
        else {
            return;
        };
        self.touches.mode = TouchMode::LongPress;
        if !self.trackpad {
            // Anchor the pointer where the finger landed, so a drag selects from there.
            self.move_to(at / self.server.screen.scale);
        }
    }

    fn key(&mut self, scancode: u32, pressed: bool) {
        let seat = &mut self.server.seat;
        if seat.keys.contains(&scancode) == pressed {
            return;
        }
        if pressed {
            seat.keys.push(scancode);
        } else {
            seat.keys.retain(|it| *it != scancode);
            self.repeat.take_if(|(key, _)| *key == scancode);
        }
        let name = seat.keyboard.name(scancode);
        let modified = seat.keyboard.press(scancode, pressed);
        if modified {
            let modifiers = seat.keyboard.modifiers();
            self.shell.events.push(Event::ModifiersChanged(modifiers));
        }
        let dropped = pressed && scancode == ESCAPE && self.server.data.drag.is_some();
        if dropped {
            self.server.cancel_drag();
        }
        let held_back = &self.server.seat.held_back;
        let ours = !pressed && held_back.contains(&scancode);
        let shortcut = dropped
            || !self.server.is_guest
                && self
                    .shell
                    .shortcut(&mut self.server, scancode, name, pressed);
        let held_back = &mut self.server.seat.held_back;
        if pressed && shortcut {
            held_back.push(scancode);
        } else {
            held_back.retain(|it| *it != scancode);
        }
        self.route_keys();
        if ours || shortcut {
            // Apps don't hear of it.
        } else if self.shell.takes_keys(&self.server) {
            self.type_key(scancode, pressed, false);
            if pressed && self.server.seat.keyboard.repeats(scancode) {
                let delay = Duration::from_millis(REPEAT.1 as u64);
                self.repeat = Some((scancode, Instant::now() + delay));
            }
        } else {
            self.server.send_key(scancode, pressed);
        }
        if modified {
            self.server.send_modifiers();
        }
    }

    /// Linux apps hear of no keys while something of ours needs them. They aren't told, because
    /// Qt misses a shortcut that comes right after an app got the keys back.
    fn route_keys(&mut self) {
        let ours = self.shell.takes_keys(&self.server);
        if std::mem::replace(&mut self.takes_keys, ours) != ours {
            if ours {
                let held: Vec<_> = self.server.seat.held().collect();
                held.into_iter()
                    .for_each(|it| self.server.send_key(it, false));
            }
            self.shell.events.push(Event::WindowFocused(ours));
            self.repeat = None;
        }
    }

    /// Hand a key to our own apps.
    fn type_key(&mut self, scancode: u32, pressed: bool, repeat: bool) {
        let keyboard = &mut self.server.seat.keyboard;
        let modifiers = keyboard.modifiers();
        if let Some(key) = keyboard.name(scancode) {
            self.shell.events.push(Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat,
                modifiers,
            });
            let Modifiers { shift, ctrl, .. } = modifiers;
            let ctrl_letter = ctrl && (shift || !self.shell.in_terminal());
            match key {
                _ if !pressed => {}
                Key::C if ctrl_letter => self.shell.events.push(Event::Copy),
                Key::Insert if ctrl => self.shell.events.push(Event::Copy),
                Key::X if ctrl_letter => self.shell.events.push(Event::Cut),
                Key::V if ctrl_letter => self.paste(),
                Key::Insert if shift => self.paste(),
                _ => {}
            }
        }
        if pressed {
            let text = self.server.seat.keyboard.text(scancode);
            if !text.is_empty() {
                self.shell.events.push(Event::Text(text));
            }
        }
    }

    fn poll_repeat(&mut self) {
        let now = Instant::now();
        if let Some((key, _)) = self.repeat.filter(|(_, at)| *at <= now) {
            self.repeat = Some((key, now + Duration::from_secs(1) / REPEAT.0 as u32));
            self.type_key(key, true, true);
        }
    }

    /// Android can interrupt a gesture without delivering its release or cancel event. Let go of
    /// the buttons and keys that are held, so input works immediately when focus returns.
    fn release_input(&mut self) {
        self.touches.reset();
        for id in self.shell_fingers.clone() {
            self.touch_shell(TouchPhase::Cancel, id, self.server.seat.pointer);
        }
        self.gesture(Gesture::Cancel);
        // The mouse and keyboard of an external display don't depend on the phone's focus.
        if self.trackpad {
            return;
        }
        self.release_held();
    }

    pub fn release_held(&mut self) {
        self.server.cancel_drag();
        self.mouse_buttons = 0;
        for button in self.server.seat.buttons.clone() {
            self.button(button, false);
        }
        // Super wasn't let go to open the apps.
        self.shell.press();
        for key in self.server.seat.keys.clone() {
            self.key(key, false);
        }
    }

    /// All events are handled: answer clients, draw what they changed, and return when something
    /// next needs attention, if nothing else happens.
    pub fn idle(&mut self) -> Option<Instant> {
        self.accept_clients();
        if let Err(error) = self.display.dispatch_clients(&mut self.server) {
            log::error!("Failed to dispatch Wayland clients: {error}");
        }
        if std::mem::take(&mut self.server.data.is_new) {
            clipboard::copy(&self.android_app, self.server.data.selection.as_ref());
        }
        self.poll_long_press();
        self.route_keys();
        self.poll_repeat();
        if self.server.stale_layout {
            self.hover_again();
        }

        let refreshed = self.frame_clock.tick();
        // While there is nothing to draw to, clients get no frame callbacks and stop drawing.
        let showing = self.renderer.is_showing();
        if !showing {
            self.shell.hidden();
        }
        if showing {
            if refreshed {
                self.drawn_since_refresh = false;
            }
            if !self.drawn_since_refresh {
                self.draw();
            }
            if refreshed || self.hidden_frame().is_some_and(|at| at <= Instant::now()) {
                self.frame_done();
            }
            if self.server.new_callbacks || self.drawn_since_refresh {
                if self.trackpad && self.android_app.native_window().is_none() {
                    let time =
                        external_display::with_surface(|surface| surface.map(|it| it.frame_time));
                    self.frame_clock.request_after(time.unwrap_or_default());
                } else {
                    self.frame_clock.request();
                }
            }
        }

        let keyboard = self.poll_keyboard();

        self.renderer.give_back_read(wake_for);
        if let Err(error) = self.display.flush_clients() {
            log::warn!("Failed to flush Wayland clients: {error}");
        }
        wake_for(self.listener.as_fd());
        wake_for(self.display.backend().poll_fd());

        let long_press = self.touches.long_press_at().map(|(_, at)| at);
        let repeat = self.repeat.map(|(_, at)| at);
        let repaint = self.shell.repaint_at();
        // The next refresh wakes us for one that is already due.
        let repaint = self.held_until().or(repaint);
        let repaint = repaint.filter(|_| showing && !self.drawn_since_refresh);
        [
            long_press,
            repeat,
            repaint,
            keyboard,
            self.hidden_frame().filter(|_| showing),
            self.frame_clock.deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn cursor(&self) -> Cursor {
        match self.over {
            Over::Client if self.server.grab.is_none() => self.server.seat.cursor.clone(),
            _ => Cursor::Icon(self.shell.output.cursor_icon),
        }
    }

    fn draw(&mut self) {
        let redrawn = match &self.server.seat.cursor {
            Cursor::Picture(surface, _) => {
                let surface = self.server.surfaces.get(&surface.id());
                surface.is_some_and(|it| it.buffer.is_some())
            }
            _ => false,
        };
        if self.renderer.recover(&self.shell.ctx) {
            self.server.dropped_pictures.clear();
            for surface in self.server.surfaces.values_mut() {
                surface.picture = None;
            }
            // Apps draw everything again when the scale changes.
            let screen = self.server.screen;
            let scale = screen.scale + 1.0;
            self.server.resize(Screen { scale, ..screen });
            self.server.resize(screen);
        }
        for id in self.server.new_pictures(wake_for) {
            self.server.stale_pictures = true;
            if let Some(surface) = self.server.surfaces.get_mut(&id) {
                self.renderer.upload(surface);
            }
        }
        self.draw_changes();
        if self.shell.has_mouse() && !self.trackpad {
            let cursor = self.cursor();
            self.pointer.tell(
                &self.android_app,
                cursor,
                redrawn,
                &self.server,
                &self.renderer,
            );
        }
    }

    fn draw_changes(&mut self) {
        let extra_scale = self.shell.shared.settings.extra_scale;
        let due = self
            .shell
            .repaint_at()
            .is_some_and(|at| at <= Instant::now());
        let due = due || self.server.stale_layout;
        if !due && !self.server.stale_pictures {
            return;
        }
        let phone = self.android_app.native_window();
        let phone = phone.filter(|_| !self.trackpad);
        if let Some(window) = phone.filter(|it| self.renderer.size != (it.width(), it.height())) {
            self.renderer.show_on(Some(&window));
            return self.resize();
        }
        if self.held_until().is_some() {
            return;
        }
        if due {
            self.shell.draw(&mut self.server, &mut self.renderer);
            self.run_commands();
        }
        self.server.stale_pictures = false;
        self.drawn_since_refresh = true;
        let screen = self.server.screen;
        if self.trackpad {
            let cursor = self.cursor();
            let cursor = self.pointer.draw(&cursor, &self.server, &mut self.renderer);
            external_display::with_surface(|surface| {
                if surface.is_some() {
                    self.renderer.paint(screen, &self.shell.shapes, cursor);
                }
            });
        } else {
            self.renderer.paint(screen, &self.shell.shapes, None);
        }
        self.painted = screen;
        self.drawn = None;
        if self.shell.shared.settings.extra_scale != extra_scale {
            self.resize();
        }
    }

    /// Until when the screen stays as it was before it changed its size, for the windows on it to
    /// draw at theirs.
    fn held_until(&self) -> Option<Instant> {
        let windows = self.server.shown_windows();
        let windows = windows.filter(|_| self.painted != self.server.screen);
        windows.filter_map(|it| self.server.waits_until(it)).max()
    }

    /// When apps that can't be seen may draw, if they wait for it. The others are told at the next
    /// refresh.
    fn hidden_frame(&self) -> Option<Instant> {
        let waits = !self.server.new_callbacks && self.server.awaits_frame();
        waits.then_some(self.hidden_frame_at)
    }

    /// The screen shows what apps drew, so they may draw their next frame.
    fn frame_done(&mut self) {
        let now = Instant::now();
        let due = now >= self.hidden_frame_at;
        let all = due || self.shell.shows_all_windows();
        if due {
            self.hidden_frame_at = now + HIDDEN_FRAME;
        }
        let shown: Vec<_> = self.server.shown_windows().map(|it| it.id).collect();
        self.server
            .frame_done(|server: &Server, surface: &WlSurface| {
                let window = server.window_of_surface(surface);
                all || window.is_none_or(|it| shown.contains(&it))
            });
    }

    fn accept_clients(&mut self) {
        loop {
            let client = match self.listener.accept() {
                Ok(Some(stream)) => {
                    let program = Arc::new(Program::behind(&stream));
                    self.display.handle().insert_client(stream, program)
                }
                Ok(None) => return,
                Err(error) => Err(error),
            };
            if let Err(error) = client {
                return log::error!("Failed to accept a Wayland client: {error}");
            }
        }
    }
}

/// End the main loop's sleep once there is something to read. Only once, or it would spin before
/// we get to read it.
fn wake_for(fd: BorrowedFd) {
    unsafe extern "C" fn wake(_: i32, _: i32, _: *mut std::ffi::c_void) -> i32 {
        // Android doesn't return to our loop for a callback alone.
        ALooper_wake(ALooper_forThread());
        0
    }
    unsafe {
        ALooper_addFd(
            ALooper_forThread(),
            fd.as_raw_fd(),
            ALOOPER_POLL_CALLBACK,
            ALOOPER_EVENT_INPUT as i32,
            Some(wake),
            null_mut(),
        );
    }
}
