//! The desktop: shows the windows of Linux apps next to our own, and hands them the input.

mod agents;
pub mod android_apps;
mod apps;
mod capture;
mod cursor;
pub mod dbus;
mod entries;
mod frame_clock;
mod gestures;
pub mod gpu;
mod history;
mod keys;
mod language;
mod menus;
mod pictures;
mod places;
mod processes;
mod render;
mod search;
mod server;
pub mod session;
pub mod settings;
pub mod shell;
pub mod system;
mod typing;
mod windows;
mod xdg;

pub use agents::Ask;
pub use apps::files::{for_android, receive};
pub use keys::scancode;
pub use server::{
    mime_types, paths, Content, CopiedPicture, Received, Selection, HTML, PHONE, UDMABUF, URI_LIST,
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
    agents::Hands,
    capture::View,
    cursor::Pointer,
    frame_clock::FrameClock,
    gestures::{Gesture, TouchMode, Touches},
    keys::ESCAPE,
    render::Renderer,
    server::{Cursor, Drag, Program, Screen, Seat, Server},
    settings::Settings,
    shell::{in_use, Shell},
    typing::Typing,
    windows::{Edges, Placement, Target, WindowId},
};
use crate::{
    android::{
        app::event_loop::{
            Touch, WindowEvent, BTN_EXTRA, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, BTN_SIDE,
        },
        clipboard, controllers, device_lock,
        external_display::{self, PointerEvent},
        printing,
        proot::{account, desktops},
        utils::ndk::{call_java, Look, BASELINE_DPI},
    },
    core::config,
};

/// Pixels the pointer moves for each that the finger moves.
const TRACKPAD_SPEED: f32 = 1.5;
/// How much farther Linux apps scroll than they are told: Firefox does by 4, GTK 3 by 7, Qt by 5
/// and Chromium by 12.
const APP_SPEED: f32 = 4.0;
/// Android says that a pen is gone right before it touches the screen. This much later it is.
const PEN_TOUCHES: Duration = Duration::from_millis(100);
/// How far outside of a window its edges can be grabbed, by a mouse and by a finger.
const REACH: f32 = 7.0;
const TOUCH_REACH: f32 = 14.0;
/// Bytes of events that wait for an app.
const EVENTS: usize = 1 << 20;
/// After this time with nobody there Android may turn the screen off.
const AWAY: Duration = Duration::from_secs(600);
/// `ViewConfiguration.getDoubleTapTimeout()`, in milliseconds.
const DOUBLE_TAP: u32 = 300;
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
    /// Where a finger tapped last, in pixels, and when.
    tapped: Option<(Pos2, u32)>,
    /// From the fingers to where they count: the second tap of two does where the first one was.
    snap: Vec2,
    /// What the mouse holds (`MotionEvent.getButtonState()`).
    mouse_buttons: i32,
    /// When the pen is gone unless it touches the screen before.
    pen_gone_at: Option<Instant>,
    /// With a real keyboard Android only shows a low toolbar, which stays. This is its height in
    /// pixels.
    toolbar: i32,
    /// The height of the title bar that Android puts over the app when that is in a window.
    title_bar: i32,
    /// The key that is held over something of ours, and when it repeats.
    repeat: Option<(u32, Instant)>,
    /// Something of ours has the keys.
    takes_keys: bool,
    typing: Typing,
    /// When someone did something last.
    used_at: Instant,
    /// The screen stays on.
    is_awake: bool,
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
        let seat = Seat::new(&settings);
        let waker = android_app.create_waker();
        // An app that is busy for a while would be disconnected once its events no longer fit.
        display.handle().set_default_max_buffer_size(EVENTS);
        let server = Server::new(display.handle(), seat, is_guest, false);
        printing::start(&android_app);
        device_lock::serve_sudo(&android_app);
        if let Some(linux) = apps::files::Linux::new() {
            xdg::set_up(&linux);
        }
        Self {
            listener: ListeningSocket::bind_absolute(socket.into())
                .expect("Failed to open the Wayland socket"),
            server,
            display,
            shell: Shell::new(android_app.clone(), settings, move || waker.wake()),
            renderer: Renderer::new().expect("Failed to start the GPU"),
            frame_clock: FrameClock::default(),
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
            tapped: None,
            snap: Vec2::ZERO,
            mouse_buttons: 0,
            pen_gone_at: None,
            toolbar: 0,
            title_bar: 0,
            repeat: None,
            takes_keys: false,
            typing: Typing::default(),
            used_at: Instant::now(),
            is_awake: false,
            android_app,
        }
    }

    /// Whether the desktop is on an external monitor, with the phone as its trackpad.
    pub fn is_trackpad(&self) -> bool {
        self.trackpad
    }

    /// Whether fingers on the phone move the pointer, which we draw then. Until a mouse does.
    fn has_pad(&self) -> bool {
        self.trackpad || self.shell.shared.settings.trackpad && !self.shell.has_mouse()
    }

    pub fn handle(&mut self, mut event: WindowEvent) {
        match &mut event {
            WindowEvent::Pointer(it) => it.at.y -= self.title_bar as f32,
            WindowEvent::Touch(it) => it.at.y -= self.title_bar as f32,
            _ => {}
        }
        if !matches!(event, WindowEvent::Resized | WindowEvent::Focused(false)) {
            self.used();
        }
        if self.interrupt_agent(&event) {
            return;
        }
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
            WindowEvent::PenGone => self.pen_gone_at = Some(Instant::now() + PEN_TOUCHES),
            WindowEvent::Resized => self.resize(),
            WindowEvent::Focused(true) => self.look_again(),
            WindowEvent::Focused(false) => self.release_input(),
            WindowEvent::Touch(touch) => {
                self.shell.set_has_mouse(false);
                self.server.pens.pen = None;
                self.server.touched_at = Some(touch.time);
                self.touch(touch);
                self.server.touched_at = None;
            }
            WindowEvent::Touchpad(Touch { phase, id, at, .. }) => {
                self.server.pens.pen = None;
                let gesture = self.touches.resolve(phase, id, at, true);
                if phase == TouchPhase::Start {
                    self.touches.mode = match id {
                        0 => TouchMode::Scroll,
                        1 => TouchMode::Pinch,
                        _ => TouchMode::Undecided,
                    };
                }
                if let Some(gesture) = gesture {
                    self.gesture(gesture);
                }
            }
        }
    }

    /// Someone is there.
    pub fn used(&mut self) {
        self.used_at = Instant::now();
        self.set_awake(true);
    }

    fn set_awake(&mut self, awake: bool) {
        if std::mem::replace(&mut self.is_awake, awake) != awake {
            call_java(&self.android_app, "FullScreen", "setAwake", |_| {
                Ok(vec![awake.into()])
            });
        }
    }

    /// Returns when to look next whether someone is still there.
    fn poll_away(&mut self) -> Option<Instant> {
        if controllers::was_used() {
            self.used();
        }
        if self.used_at.elapsed() >= AWAY {
            let plays = self.shell.notices.bus.players.any_plays();
            match plays || in_use::any() || self.trackpad || self.server.stays_awake() {
                true => self.used_at = Instant::now(),
                false => self.set_awake(false),
            }
        }
        self.is_awake.then_some(self.used_at + AWAY)
    }

    /// The phone's window is there to draw to.
    pub fn resume(&mut self) {
        self.used();
        self.on_external_display();
        session::start(&self.android_app, self.server.scale());
    }

    /// Size the desktop to the external displays or to the phone's window, and draw it again.
    pub fn resize(&mut self) {
        let look = Look::read(&self.android_app);
        self.title_bar = if self.trackpad { 0 } else { look.title_bar };
        let settings = &mut self.shell.shared.settings;
        settings.android_is_dark = look.is_dark;
        settings.android_accent = look.accent;
        let screen = |id, name: String, size: (i32, i32), density_dpi: i32, extra: f32| {
            // As large as Android's own apps, unless that leaves too little room for windows.
            let density = density_dpi as f32 / BASELINE_DPI as f32 * look.font_scale;
            let fits = density.min(size.0.min(size.1) as f32 / 480.0);
            // In quarters: many apps can't draw sharply in between.
            let scale = ((fits + extra) * 4.0).round() / 4.0;
            Screen::new(id, name, size, scale.max(0.75))
        };
        let mut screens = external_display::with_surfaces(|surfaces| {
            let mut all: Vec<_> = surfaces.iter().collect();
            // Monitors come before the wireless display, unless the user moves them.
            all.sort_by_key(|(_, it)| it.is_wireless);
            for (_, surface) in &all {
                if !settings.displays.iter().any(|it| it.0 == surface.name) {
                    settings.displays.push((surface.name.clone(), 0.0));
                }
            }
            let place = |name: &str| settings.displays.iter().position(|it| it.0 == name);
            all.sort_by_key(|(_, it)| place(&it.name));
            let screens = all.into_iter().map(|(id, it)| {
                let extra = *settings.extra_scale(&it.name);
                screen(*id, it.name.clone(), it.size, it.density_dpi, extra)
            });
            screens.collect::<Vec<_>>()
        });
        if self.server.is_guest {
            screens.truncate(1);
        }
        if let (true, Some(window)) = (screens.is_empty(), self.android_app.native_window()) {
            let size = (window.width(), window.height());
            let extra = *settings.extra_scale("Phone");
            let mut phone = screen(PHONE, "Phone".into(), size, look.density_dpi, extra);
            phone.height = (size.1 - self.title_bar - self.toolbar).max(1);
            screens.push(phone);
        }
        if !screens.is_empty() {
            let is_there = |old: &Screen| screens.iter().any(|it| it.id == old.id);
            let gone = !self.server.screens.iter().all(is_there);
            let resized = self.server.set_screens(screens);
            self.shell.measure(&mut self.server);
            self.server.arrange(&resized);
            if gone && self.server.focus.is_none() {
                // It may have shown an empty virtual desktop.
                self.server.focus_top();
            }
        }
        self.redraw();
    }

    /// Draw to the external displays if some are connected, otherwise back to the phone's screen.
    pub fn on_external_display(&mut self) {
        let mut windows = external_display::with_surfaces(|surfaces| {
            let windows = surfaces.iter().map(|(id, it)| (*id, it.window.clone()));
            windows.collect::<Vec<_>>()
        });
        let connected = !windows.is_empty();
        self.user_came(false);
        let switched = connected != self.trackpad;
        // What was held can't be released from the other screen.
        self.trackpad = false;
        self.release_input();
        self.trackpad = connected;
        let phone = self.android_app.native_window();
        windows.extend(phone.map(|it| (PHONE, it)));
        self.renderer.show_on(&windows);
        if connected {
            // Android's keyboard covers nothing there.
            (self.shell.keyboard, self.toolbar) = (0.0, 0);
            // The phone's screen is a blank trackpad; `TrackpadControls` draws its outline on top.
            let phone = Screen::new(PHONE, String::new(), (1, 1), 1.0);
            self.renderer.paint(&phone, 0, &[], None);
            windows.retain(|it| it.0 != PHONE);
            self.renderer.show_on(&windows);
        }
        self.resize();
        if self.has_pad() {
            let pointer = self.server.seat.pointer;
            self.move_to(match switched || pointer == Pos2::ZERO {
                true => self.server.screens[0].rect().center(),
                // Its screen may be gone.
                false => self.server.reach(pointer),
            });
        }
    }

    /// The phone's window is about to go away.
    pub fn suspend(&mut self) {
        self.release_input();
        self.shell.keep_open(&mut self.server, true);
        if !self.trackpad {
            self.renderer.show_on(&[]);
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
        self.drawn_since_refresh = false;
    }

    /// A mouse or a pen: it moves the cursor, and its buttons and wheel go straight to the desktop.
    fn on_pointer(&mut self, event: PointerEvent) {
        self.shell.set_has_mouse(true);
        self.server.pens.pen = event.pen;
        self.pen_gone_at = None;
        if let Some(id) = event.screen {
            let screen = self.server.screen(id);
            self.move_to(screen.origin + event.at / screen.scale);
        } else {
            // Mouse counts, scaled up on monitors larger than 1080p so crossing them is no chore.
            let screen = self.server.pointer_screen();
            let speed = (screen.width as f32 / 1920.0).max(1.0);
            let speed = speed * self.shell.shared.settings.pointer_speed();
            self.move_by(event.at * speed / screen.scale);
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
        let mut by = vec2(event.scroll.x, -event.scroll.y);
        if self.shell.shared.settings.natural_mouse {
            by = -by;
        }
        if by != Vec2::ZERO {
            self.scroll(AxisSource::Wheel, by);
        }
    }

    fn move_to(&mut self, at: Pos2) {
        let by = at - std::mem::replace(&mut self.mouse, at);
        self.move_pointer(at, by);
    }

    fn move_by(&mut self, by: Vec2) {
        let mut to = self.server.seat.pointer + by;
        if self.shell.keyboard > 0.0 {
            // It would be behind that.
            let bottom = self.server.screens[0].rect().bottom();
            to.y = to.y.min(bottom - self.shell.keyboard - 10.0);
        }
        self.move_pointer(to, by);
    }

    fn move_pointer(&mut self, to: Pos2, by: Vec2) {
        if self.server.seat.is_locked() {
            return self.server.send_motion(by);
        }
        if !self.has_pad() && !self.server.screens[0].rect().contains(to) {
            if let Some((what, mime_type)) = self.server.hand_over() {
                clipboard::drag(&self.android_app, &what, mime_type);
            }
        }
        // We draw it there, and no longer where it was.
        if self.has_pad() {
            self.server.mark_stale(None);
        }
        self.server.seat.pointer = self.server.reach(to);
        if self.has_pad() {
            self.server.mark_stale(None);
        }
        let slop = self.touches.slop / self.scale();
        self.tap.take_if(|(it, _)| it.distance(to) > slop);
        self.over = self.hover();
        self.moved(by);
    }

    /// Of the screen with the pointer.
    fn scale(&self) -> f32 {
        self.server.pointer_screen().scale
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
            return Target::Nothing;
        }
        match self.server.target_at(at, reach) {
            Target::Nothing if self.shell.has_icons() => Target::Ground,
            target => target,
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
            self.server.data.has_selected &= button != BTN_LEFT;
            self.shell.press(&mut self.server);
        } else {
            held.retain(|it| *it != button);
        }
        if pressed && self.server.seat.buttons.len() == 1 {
            let window = self.press_window();
            if window.is_some_and(|it| self.hold_window(it, button)) {
                self.server.hover(None);
                // As if its app had asked for it.
                self.over = Over::Client;
                return;
            }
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

    /// While Super is held, a window can be moved and resized anywhere, and hears nothing of it.
    fn hold_window(&mut self, id: WindowId, button: u32) -> bool {
        let Some(window) = self.server.find(id) else {
            return false;
        };
        let is_free = window.placement != Placement::Fullscreen && !self.server.is_guest;
        if !is_free || !self.server.seat.holds_super() {
            return false;
        }
        let by = self.server.seat.pointer - window.frame_rect(&self.server).center();
        match button {
            BTN_LEFT => self.server.start_move(id),
            BTN_RIGHT => {
                let edges = Edges {
                    left: by.x < 0.0,
                    top: by.y < 0.0,
                    right: by.x >= 0.0,
                    bottom: by.y >= 0.0,
                };
                self.server.start_resize(id, edges);
            }
            _ => return false,
        }
        true
    }

    /// A click brings a window to the front, and closes menus it isn't on.
    fn press_window(&mut self) -> Option<WindowId> {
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
            Target::Ground => {
                self.server.close_popups(None);
                self.server.set_focus(None);
                return None;
            }
            Target::Nothing => {
                self.server.close_popups(None);
                return None;
            }
        };
        if self.server.focus != Some(window) {
            self.server.raise(window);
        }
        Some(window)
    }

    fn click(&mut self, button: u32) {
        self.button(button, true);
        self.button(button, false);
    }

    fn touch(&mut self, touch: Touch) {
        let (phase, id, mut at) = (touch.phase, touch.id, touch.at);
        let is_first = self.touches.is_empty() && self.shell_fingers.is_empty();
        if phase == TouchPhase::Start && is_first {
            let reach = self.touches.slop * if self.is_on_text() { 3.0 } else { 2.0 };
            let is_soon = |last: u32| touch.time.wrapping_sub(last) < DOUBLE_TAP;
            let last = self.tapped.filter(|_| !self.has_pad());
            let again = last.filter(|it| is_soon(it.1) && it.0.distance(at) < reach);
            self.snap = again.map_or(Vec2::ZERO, |(place, _)| place - at);
        }
        at += self.snap;
        if !self.trackpad {
            let at = at / self.scale();
            if phase == TouchPhase::Start && !self.shell_fingers.is_empty() {
                self.shell_fingers.push(id);
            } else if phase == TouchPhase::Start && self.touches.is_empty() && !self.has_pad() {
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
        if let Some(gesture) = self.touches.resolve(phase, id, at, self.has_pad()) {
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
        let scale = self.scale();
        let trackpad = self.has_pad();
        match gesture {
            // Which button (if any) this presses is only known once the finger moves, lifts, or
            // sits still long enough to be a long press.
            Gesture::Down(at) => self.move_to(at / scale),
            Gesture::Drag(at) => {
                self.button(BTN_LEFT, true);
                self.move_to(at / scale);
            }
            Gesture::Motion(by) => {
                let is_held = self.server.seat.buttons.contains(&BTN_LEFT);
                if self.touches.mode == TouchMode::Drag && !is_held {
                    // Ours only look where the pointer is when they draw, so it moves after that.
                    return self.button(BTN_LEFT, true);
                }
                let speed = TRACKPAD_SPEED * self.shell.shared.settings.pointer_speed();
                self.move_by(by * speed / scale);
            }
            Gesture::Scroll { by, on_pad } => {
                // A second finger can turn a drag into a scroll.
                self.interrupt();
                // On the screen the content follows the finger, the way Android does.
                let by = match on_pad {
                    false => -by / APP_SPEED,
                    true if self.shell.shared.settings.natural_touchpad => -by,
                    true => by,
                };
                self.scroll(AxisSource::Finger, by / scale);
            }
            Gesture::Pinch(by) => {
                self.interrupt();
                match self.over {
                    Over::Client => self.server.send_pinch(by),
                    Over::Shell => self.shell.events.push(Event::Zoom(by)),
                    Over::Nothing => {}
                }
            }
            Gesture::Swipe(by) => {
                self.interrupt();
                if !self.server.is_guest {
                    self.server.step_space(by);
                }
            }
            Gesture::Up { mode, at, fingers } => {
                if self.server.seat.buttons.contains(&BTN_LEFT) {
                    if !trackpad && mode == TouchMode::Drag {
                        self.move_to(at / scale);
                    }
                    self.button(BTN_LEFT, false);
                    if mode != TouchMode::LongPress {
                        return;
                    }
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
    /// Moving afterwards drags with the left button held, lifting instead fires a right click. Text
    /// is selected right away, a word at a time, unless some is: that may be what the menu is for.
    fn poll_long_press(&mut self) {
        let Some((at, _)) = self
            .touches
            .long_press_at()
            .filter(|(_, time)| *time <= Instant::now())
        else {
            return;
        };
        self.touches.mode = TouchMode::LongPress;
        if !self.has_pad() {
            // Anchor the pointer where the finger landed, so a drag selects from there.
            self.move_to(at / self.scale());
            if self.is_on_text() && !self.server.data.has_selected {
                self.click(BTN_LEFT);
                // Qt takes two clicks at the same time for one.
                std::thread::sleep(Duration::from_millis(1));
                self.button(BTN_LEFT, true);
            }
        }
    }

    /// Whether an app shows the mouse cursor for text.
    fn is_on_text(&self) -> bool {
        let text = Cursor::Icon(egui::CursorIcon::Text);
        self.over == Over::Client && self.server.seat.cursor == text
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
            || !self.server.is_guest && self.shell.shortcut(&mut self.server, scancode, pressed);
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
                let delay = Duration::from_millis(self.server.seat.repeat.0 as u64);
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
        let window = self
            .server
            .focused_window()
            .filter(|_| !self.shell.is_open());
        controllers::set_heard(!ours || window.is_some_and(|it| it.app_id == "terminal"));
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
            let rate = self.server.seat.repeat.1 as u32;
            self.repeat = Some((key, now + Duration::from_secs(1) / rate.max(1)));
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
        self.server.pens.pen = None;
        self.mouse_buttons = 0;
        for button in self.server.seat.buttons.clone() {
            self.button(button, false);
        }
        // Super wasn't let go to open the apps.
        self.shell.press(&mut self.server);
        for key in self.server.seat.keys.clone() {
            self.key(key, false);
        }
        controllers::let_go();
    }

    /// All events are handled: answer clients, draw what they changed, and return when something
    /// next needs attention, if nothing else happens.
    pub fn idle(&mut self) -> Option<Instant> {
        accept(&self.listener, &self.display);
        if let Err(error) = self.display.dispatch_clients(&mut self.server) {
            log::error!("Failed to dispatch Wayland clients: {error}");
        }
        if std::mem::take(&mut self.server.data.is_new) {
            clipboard::copy(&self.android_app, self.server.data.selection.as_ref());
        }
        self.poll_long_press();
        let now = Instant::now();
        if self.pen_gone_at.take_if(|at| *at <= now).is_some() {
            self.server.pens.pen = None;
        }
        if self.server.has_lost_pen() {
            self.server.hover(None);
            self.over = Over::Nothing;
        }
        self.route_keys();
        self.poll_repeat();
        if self.server.stale_layout {
            self.hover_again();
        }

        let agents = self.serve_agents();
        let hang = self.server.check_pings();

        let refreshed = self.frame_clock.tick();
        // While there is nothing to draw to, clients get no frame callbacks and stop drawing.
        let showing = self.renderer.is_showing();
        if !showing {
            self.shell.hidden();
            // Agents go on.
            let dropped = self.server.dropped_pictures.drain(..);
            self.renderer.free_textures(dropped);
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
                let several = self.server.screens.len() > 1;
                if self.trackpad && (several || self.android_app.native_window().is_none()) {
                    let time = external_display::with_surfaces(|surfaces| {
                        surfaces.values().map(|it| it.frame_time).min()
                    });
                    self.frame_clock.request_after(time.unwrap_or_default());
                } else {
                    self.frame_clock.request();
                }
            }
        }

        let keyboard = self.poll_keyboard();

        self.share(showing);
        self.renderer.develop_shots(wake_for);
        self.renderer.give_back_read(wake_for);
        if let Err(error) = self.display.flush_clients() {
            log::warn!("Failed to flush Wayland clients: {error}");
        }
        wake_for(self.listener.as_fd());
        wake_for(self.display.backend().poll_fd());

        let away = self.poll_away();
        let long_press = self.touches.long_press_at().map(|(_, at)| at);
        let repeat = self.repeat.map(|(_, at)| at);
        let held = self.server.screens.iter().map(|it| self.held_until(it));
        let held: Vec<_> = held.collect();
        let repaint = self.shell.repaint_at().filter(|_| held.contains(&None));
        // The next refresh wakes us for one that is already due.
        let repaint = held.into_iter().flatten().chain(repaint).min();
        let repaint = repaint.filter(|_| showing && !self.drawn_since_refresh);
        [
            long_press,
            self.pen_gone_at,
            repeat,
            repaint,
            agents,
            hang,
            keyboard,
            away,
            self.hidden_frame().filter(|_| showing),
            self.frame_clock.deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn cursor(&self) -> Cursor {
        match self.over {
            // The agent has its own.
            _ if self.shell.shared.agents.turn.is_some() => Cursor::Hidden,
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
            self.server.draw_again();
            for agent in &self.shell.shared.agents.all {
                if let Some(screen) = &agent.screen {
                    screen.borrow_mut().server.draw_again();
                }
            }
        }
        for id in self.server.new_pictures(wake_for) {
            let Some(surface) = self.server.surfaces.get_mut(&id) else {
                continue;
            };
            self.renderer.upload(surface);
            let surface = surface.id.clone();
            let window = self.server.window_of_surface(&surface);
            let shown = window.and_then(|it| self.server.find(it));
            if shown.is_none_or(|it| it.is_shown(&self.server)) || self.shell.shows_all_windows() {
                self.server.mark_stale(window);
            }
            if self.shell.picker.is_some() {
                // It shows those of all screens.
                self.server.mark_stale(None);
            }
            self.server
                .changed(|it| window.map(View::Window) == Some(it));
        }
        self.draw_changes();
        if self.shell.has_mouse() && !self.trackpad {
            let cursor = self.cursor();
            self.pointer.tell(
                &self.android_app,
                cursor,
                redrawn,
                &self.server,
                &mut self.renderer,
            );
        }
    }

    fn draw_changes(&mut self) {
        let due = self
            .shell
            .repaint_at()
            .is_some_and(|at| at <= Instant::now());
        let due = due || self.server.stale_layout;
        if !due && !self.server.screens.iter().any(|it| it.is_stale) {
            return;
        }
        let phone = self.android_app.native_window();
        let phone = phone.filter(|_| !self.trackpad);
        if let Some(window) = phone.filter(|it| !self.renderer.fits(PHONE, it)) {
            self.renderer.show_on(&[(PHONE, window)]);
            return self.resize();
        }
        let mut screens = self.server.screens.iter();
        if screens.all(|it| self.held_until(it).is_some()) {
            return;
        }
        if due {
            let picture = self.shell.asked_picture(&self.server);
            // Or an app closed a menu.
            let moves = self.server.stale_layout;
            self.shell.draw(&mut self.server, &mut self.renderer);
            let ours = &self.shell.pictures;
            self.server.changed(|it| match it {
                View::Window(id) => moves || ours.contains_key(&id),
                View::Screen(_) => false,
            });
            self.run_commands();
            if let Some(view) = picture {
                self.take_picture(view);
            }
        }
        self.drawn_since_refresh = true;
        let cursor = self.cursor();
        let pointer = self.server.pointer_screen().id;
        let several = self.server.screens.len() > 1;
        let has_pad = self.has_pad();
        external_display::with_surfaces(|surfaces| {
            for index in 0..self.server.screens.len() {
                let screen = &self.server.screens[index];
                let external = surfaces.get(&screen.id);
                // One that refreshes less often than others waits for its turn.
                let waits = external.filter(|_| several).is_some_and(|it| {
                    let last = self.renderer.painted(screen.id);
                    last.is_some_and(|(_, at)| at.elapsed() < it.frame_time.mul_f32(0.8))
                });
                let is_gone = self.trackpad && external.is_none();
                if !screen.is_stale || waits || is_gone || self.held_until(screen).is_some() {
                    continue;
                }
                let cursor = match has_pad && screen.id == pointer {
                    true => self.pointer.draw(&cursor, &self.server, &mut self.renderer),
                    false => None,
                };
                let shapes = &self.shell.shapes[index];
                let screen = &self.server.screens[index];
                let above = self.title_bar * i32::from(screen.id == PHONE);
                self.renderer.paint(screen, above, shapes, cursor);
                self.server.screens[index].is_stale = false;
                let shown = View::Screen(self.server.screens[index].id);
                self.server.changed(|it| it == shown);
            }
        });
        self.drawn = None;
        if std::mem::take(&mut self.shell.resizes) {
            self.resize();
        }
    }

    /// Until when a screen stays as it was before it changed its size, for the windows on it to
    /// draw at theirs.
    fn held_until(&self, screen: &Screen) -> Option<Instant> {
        let painted = self.renderer.painted(screen.id).map(|(mode, _)| mode);
        let windows = self.server.shown_windows();
        let windows = windows.filter(|it| it.screen == screen.id && painted != Some(screen.mode()));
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
                all || window
                    .is_none_or(|it| shown.contains(&it) || server.is_watched(View::Window(it)))
            });
    }
}

fn accept(listener: &ListeningSocket, display: &Display<Server>) {
    loop {
        let client = match listener.accept() {
            Ok(Some(stream)) => {
                let program = Arc::new(Program::behind(&stream));
                display.handle().insert_client(stream, program)
            }
            Ok(None) => return,
            Err(error) => Err(error),
        };
        if let Err(error) = client {
            return log::error!("Failed to accept a Wayland client: {error}");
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
