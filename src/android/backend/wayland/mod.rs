mod event_handler;
mod frame_clock;
mod gestures;
mod keymap;
mod output_state;
mod screen;
mod seat;
mod server;
mod window;

pub use event_handler::{
    handle, idle, on_external_display, on_external_pointer, resize_desktop, set_keyboard_inset,
};
pub use keymap::scancode;

use std::{
    collections::HashMap,
    path::Path,
    time::{Duration, Instant},
};

use android_activity::AndroidApp;
use wayland_server::{Display, ListeningSocket};

use self::{frame_clock::FrameClock, server::Server};
use crate::{
    android::{
        app::event_loop::Position,
        utils::ndk::{long_press_timeout, touch_slop_px},
    },
    core::config,
};

/// What the fingers currently on screen are doing, following Android's gesture conventions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchMode {
    /// Still within touch slop and the long-press timeout: could become anything.
    Undecided,
    /// Moved past touch slop before the long press fired.
    Scroll,
    /// As a trackpad: one finger moved past touch slop, so it moves the cursor.
    Move,
    /// Long-press timeout elapsed without moving; no button sent yet.
    LongPress,
    /// Moved after a long press: left button held down.
    Drag,
}

pub struct WaylandBackend {
    pub android_app: AndroidApp,
    display: Display<Server>,
    listener: ListeningSocket,
    server: Server,
    frame_clock: FrameClock,
    /// A frame was already drawn for the upcoming refresh, so the next one waits for it.
    drawn_since_refresh: bool,
    /// The desktop is on an external display, with the phone as its trackpad.
    trackpad: bool,
    /// Active touch points keyed by pointer id.
    touch_points: HashMap<i32, Position>,
    /// Centroid of the active touch points at the last scroll update.
    scroll_centroid: Option<Position>,
    /// What the current gesture has been resolved to.
    touch_mode: TouchMode,
    /// Where and when the gesture's first finger landed.
    touch_down: Option<(Position, Instant)>,
    /// `ViewConfiguration.getScaledTouchSlop()`.
    touch_slop_px: f64,
    long_press_timeout: Duration,
    /// Whether a synthesized button press is currently held (an in-progress drag).
    dragging: bool,
    /// Most fingers down at once during the current gesture.
    touch_fingers: usize,
    /// Buttons held by a mouse on the external display (`MotionEvent.getButtonState()`).
    external_buttons: i32,
    /// How much of the bottom of the phone's screen the Android keyboard covers, in pixels.
    keyboard_inset: i32,
}

impl WaylandBackend {
    pub fn new(android_app: AndroidApp) -> Self {
        let display = Display::new().expect("Failed to create the Wayland display");
        let socket = Path::new(config::arch_fs_root())
            .join("tmp")
            .join(config::WAYLAND_SOCKET_NAME);
        Self {
            listener: ListeningSocket::bind_absolute(socket)
                .expect("Failed to open the Wayland socket"),
            server: Server::new(&display.handle()),
            display,
            frame_clock: FrameClock::default(),
            drawn_since_refresh: false,
            trackpad: false,
            touch_points: HashMap::new(),
            scroll_centroid: None,
            touch_mode: TouchMode::Undecided,
            touch_down: None,
            touch_slop_px: touch_slop_px(&android_app),
            long_press_timeout: long_press_timeout(&android_app),
            dragging: false,
            touch_fingers: 0,
            external_buttons: 0,
            keyboard_inset: 0,
            android_app,
        }
    }

    /// Forget the in-flight gesture. Callers holding a pressed button must release it first.
    fn reset_touch_state(&mut self) {
        self.touch_points.clear();
        self.scroll_centroid = None;
        self.touch_mode = TouchMode::Undecided;
        self.touch_down = None;
        self.touch_fingers = 0;
    }

    /// Whether the phone's own window is there to draw to (not while the app is in the background).
    pub fn window_visible(&self) -> bool {
        self.android_app.native_window().is_some()
    }

    /// Whether the desktop is on an external monitor, with the phone as its trackpad.
    pub fn is_trackpad(&self) -> bool {
        self.trackpad
    }
}
