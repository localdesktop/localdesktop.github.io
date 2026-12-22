//! The app's main loop, on top of `android-activity`: hands window, input and [`AppUserEvent`]s to
//! [`PolarBearApp`], and sleeps in between.

use std::sync::mpsc::{self, Receiver, SendError, Sender};
use std::time::Instant;

use android_activity::{
    input::{Axis, InputEvent, KeyAction, MotionAction, MotionEvent, Pointer, Source, ToolType},
    AndroidApp, AndroidAppWaker, InputStatus, MainEvent, PollEvent,
};

use super::build::PolarBearApp;
use crate::android::{accessibility::AppUserEvent, backend::wayland::scancode};

extern "C" {
    fn _exit(status: i32) -> !;
}

/// Linux input event codes of the mouse buttons (`linux/input-event-codes.h`).
pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;
pub const BTN_MIDDLE: u32 = 0x112;
const BTN_FORWARD: u32 = 0x115;
const BTN_BACK: u32 = 0x116;

/// A position on the phone's screen, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    Started,
    Moved,
    Ended,
    Cancelled,
}

#[derive(Clone, Copy, Debug)]
pub struct Touch {
    pub phase: TouchPhase,
    pub id: i32,
    pub position: Position,
}

/// What happened to the phone's window.
#[derive(Clone, Copy, Debug)]
pub enum WindowEvent {
    Resized {
        width: i32,
        height: i32,
    },
    Redraw,
    Focused(bool),
    Key {
        scancode: u32,
        pressed: bool,
    },
    PointerMoved(Position),
    PointerButton {
        button: u32,
        pressed: bool,
    },
    /// Wheel notches, positive up and left as Android reports them.
    Wheel {
        x: f64,
        y: f64,
    },
    Touch(Touch),
}

/// Sends events to the main loop from any thread, and wakes it up.
#[derive(Clone)]
pub struct EventLoopProxy {
    events: Sender<AppUserEvent>,
    waker: AndroidAppWaker,
}

impl EventLoopProxy {
    pub fn send_event(&self, event: AppUserEvent) -> Result<(), SendError<AppUserEvent>> {
        self.events.send(event)?;
        self.waker.wake();
        Ok(())
    }
}

pub struct EventLoop {
    android_app: AndroidApp,
    proxy: EventLoopProxy,
    user_events: Receiver<AppUserEvent>,
}

impl EventLoop {
    pub fn new(android_app: AndroidApp) -> Self {
        let (events, user_events) = mpsc::channel();
        let waker = android_app.create_waker();
        Self {
            android_app,
            proxy: EventLoopProxy { events, waker },
            user_events,
        }
    }

    pub fn create_proxy(&self) -> EventLoopProxy {
        self.proxy.clone()
    }

    pub fn run(self, app: &mut PolarBearApp) -> ! {
        // Between `Resume` and `Pause`. Resizes and redraws wait for it.
        let mut running = false;
        let mut resized = false;
        let mut redraw = false;
        let mut deadline: Option<Instant> = None;
        loop {
            let timeout = deadline.map(|at| at.saturating_duration_since(Instant::now()));
            self.android_app.poll_events(timeout, |event| {
                let PollEvent::Main(event) = event else {
                    return;
                };
                match event {
                    // Android takes the window back right after this returns.
                    MainEvent::TerminateWindow { .. } => app.suspended(),
                    MainEvent::InitWindow { .. } => app.resumed(),
                    MainEvent::Resume { .. } => running = true,
                    MainEvent::Pause => running = false,
                    MainEvent::WindowResized { .. } => resized = true,
                    MainEvent::RedrawNeeded { .. } => redraw = true,
                    // The density may have changed, even when the size didn't.
                    MainEvent::ConfigChanged { .. } => self.notify_size(app),
                    MainEvent::GainedFocus => app.window_event(WindowEvent::Focused(true)),
                    MainEvent::LostFocus => app.window_event(WindowEvent::Focused(false)),
                    // Android's main thread now waits for this one to end, but others still hold
                    // on to it. Opening the app again takes a new process.
                    MainEvent::Destroy => unsafe { _exit(0) },
                    _ => {}
                }
            });
            // On every turn: Android reports no new input until the last was read.
            self.dispatch_input(app);
            while let Ok(event) = self.user_events.try_recv() {
                app.user_event(event);
            }
            if running && std::mem::take(&mut resized) {
                self.notify_size(app);
            }
            if running && std::mem::take(&mut redraw) {
                app.window_event(WindowEvent::Redraw);
            }
            deadline = app.about_to_wait();
        }
    }

    fn notify_size(&self, app: &mut PolarBearApp) {
        if let Some(window) = self.android_app.native_window() {
            app.window_event(WindowEvent::Resized {
                width: window.width(),
                height: window.height(),
            });
        }
    }

    fn dispatch_input(&self, app: &mut PolarBearApp) {
        let mut events = match self.android_app.input_events_iter() {
            Ok(events) => events,
            Err(error) => {
                log::warn!("Failed to read input events: {error}");
                return;
            }
        };
        while events.next(|event| match event {
            InputEvent::KeyEvent(key) => {
                use android_activity::input::Keycode::{VolumeDown, VolumeMute, VolumeUp};
                if matches!(key.key_code(), VolumeUp | VolumeDown | VolumeMute) {
                    return InputStatus::Unhandled;
                }
                // Repeats are up to the Linux side.
                if key.repeat_count() == 0 {
                    if let Some(scancode) = scancode(key.key_code()) {
                        app.window_event(WindowEvent::Key {
                            scancode,
                            pressed: key.action() == KeyAction::Down,
                        });
                    }
                }
                InputStatus::Handled
            }
            InputEvent::MotionEvent(motion) => {
                // Samsung DeX reports its trackpad as a finger, but its source as a mouse.
                let pointer = motion.pointer_at_index(motion.pointer_index());
                if pointer.tool_type() != ToolType::Finger || is_mouse(motion) {
                    on_mouse(motion, &pointer, app);
                } else {
                    on_touch(motion, app);
                }
                InputStatus::Handled
            }
            _ => InputStatus::Handled,
        }) {}
    }
}

fn is_mouse(motion: &MotionEvent) -> bool {
    matches!(motion.source(), Source::Mouse | Source::Touchpad)
}

fn position(pointer: &Pointer) -> Position {
    Position {
        x: pointer.x() as f64,
        y: pointer.y() as f64,
    }
}

fn on_mouse(motion: &MotionEvent, pointer: &Pointer, app: &mut PolarBearApp) {
    let action = motion.action();
    match action {
        MotionAction::HoverMove | MotionAction::Move => {
            app.window_event(WindowEvent::PointerMoved(position(pointer)));
        }
        // A mouse sends these around the button events.
        MotionAction::Down | MotionAction::Up if is_mouse(motion) => {}
        MotionAction::ButtonPress
        | MotionAction::ButtonRelease
        | MotionAction::PointerDown
        | MotionAction::PointerUp
        | MotionAction::Down
        | MotionAction::Up
        | MotionAction::Cancel => {
            // `action_button()` crashes before Android 13. This is the state after the event, so
            // it can be empty on release: see `reconcile_pointer_button`.
            let buttons = motion.button_state();
            let button = if buttons.primary() {
                BTN_LEFT
            } else if buttons.secondary() {
                BTN_RIGHT
            } else if buttons.teriary() {
                BTN_MIDDLE
            } else if buttons.back() {
                BTN_BACK
            } else if buttons.forward() {
                BTN_FORWARD
            } else if !buttons.stylus_primary() && buttons.stylus_secondary() {
                BTN_RIGHT
            } else {
                BTN_LEFT
            };
            app.window_event(WindowEvent::PointerButton {
                button,
                pressed: matches!(
                    action,
                    MotionAction::ButtonPress | MotionAction::PointerDown | MotionAction::Down
                ),
            });
        }
        MotionAction::Scroll => {
            let x = pointer.axis_value(Axis::Hscroll) as f64;
            let y = pointer.axis_value(Axis::Vscroll) as f64;
            if x != 0.0 || y != 0.0 {
                app.window_event(WindowEvent::Wheel { x, y });
            }
        }
        _ => {}
    }
}

fn on_touch(motion: &MotionEvent, app: &mut PolarBearApp) {
    let phase = match motion.action() {
        MotionAction::Down | MotionAction::PointerDown => TouchPhase::Started,
        MotionAction::Up | MotionAction::PointerUp => TouchPhase::Ended,
        MotionAction::Move => TouchPhase::Moved,
        MotionAction::Cancel => TouchPhase::Cancelled,
        _ => return,
    };
    let mut send = |pointer: &Pointer| {
        app.window_event(WindowEvent::Touch(Touch {
            phase,
            id: pointer.pointer_id(),
            position: position(pointer),
        }))
    };
    match phase {
        TouchPhase::Started | TouchPhase::Ended => {
            send(&motion.pointer_at_index(motion.pointer_index()))
        }
        TouchPhase::Moved | TouchPhase::Cancelled => {
            motion.pointers().for_each(|pointer| send(&pointer))
        }
    }
}
