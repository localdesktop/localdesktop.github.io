//! The app's main loop, on top of `android-activity`: hands window, input and [`AppUserEvent`]s to
//! [`PolarBearApp`], and sleeps in between.

use std::array;
use std::cell::Cell;
use std::ffi::c_void;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use android_activity::{
    input::{
        Axis, InputEvent, KeyAction, Keycode, MotionAction, MotionEvent, Pointer, Source, ToolType,
    },
    AndroidApp, AndroidAppWaker, InputStatus, MainEvent, PollEvent,
};
use egui::{pos2, vec2, Pos2, TouchPhase};
use ndk::event;
use ndk_sys::{ANativeActivity, ANativeActivity_onCreate, ANativeWindow};

use super::build::PolarBearApp;
use crate::android::{
    accessibility::{is_for_android, is_new_key},
    bridges,
    clipboard::AndroidDrag,
    controllers,
    desktop::{scancode, system, Ask, Content, Selection, PHONE},
    external_display::{Pen, PointerEvent},
    utils::ndk::call_java,
};

extern "C" {
    fn _exit(status: i32) -> !;
}

/// Linux input event codes of the mouse buttons (`linux/input-event-codes.h`).
pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;
pub const BTN_MIDDLE: u32 = 0x112;
/// Back and forward on a mouse.
pub const BTN_SIDE: u32 = 0x113;
pub const BTN_EXTRA: u32 = 0x114;

#[derive(Clone, Copy, Debug)]
pub struct Touch {
    pub phase: TouchPhase,
    pub id: i32,
    /// On the phone's screen, in pixels.
    pub at: Pos2,
    /// See `Server::time`.
    pub time: u32,
}

/// What happened to the phone's window.
#[derive(Clone, Copy, Debug)]
pub enum WindowEvent {
    Resized,
    Focused(bool),
    Key {
        scancode: u32,
        pressed: bool,
    },
    /// Android's way out of menus and such.
    Back,
    /// A mouse or a pen on the phone's screen.
    Pointer(PointerEvent),
    /// The pen left the screen.
    PenLifted,
    /// The screen no longer feels it, or it touches the screen next.
    PenGone,
    Touch(Touch),
    /// Two fingers on a touchpad, which Android turns into one that scrolls or two that zoom.
    Touchpad(Touch),
}

/// What the rest of the app tells the main loop.
#[derive(Clone, Debug)]
pub enum AppUserEvent {
    /// The first-run setup is done; swap the setup screen for the desktop.
    SetupFinished,
    /// Android waits for a frame, until this is gone.
    Redraw(Sender<()>),
    /// A key from the keyboard service, the Android keyboard or a wireless viewer.
    Key {
        scancode: u32,
        pressed: bool,
    },
    /// An external display's surface appeared, changed or went away.
    ExternalDisplayChanged,
    ExternalPointer(PointerEvent),
    /// A wireless viewer is gone or looks at something else, with keys and buttons still held.
    ReleaseInput,
    /// How much of the phone's screen the Android keyboard now covers, in pixels, and will once it
    /// came to rest.
    KeyboardInset {
        covered: i32,
        end: i32,
    },
    /// The Android keyboard wrote this, in place of what it removed before the cursor.
    Typed {
        removed: String,
        text: String,
    },
    /// Something was copied in Android: its types, unless nothing is there anymore, and whether it
    /// is a password.
    Copied(Option<String>, bool),
    /// This is what was copied, here or there.
    Known(Selection, Arc<Content>),
    Dragged(AndroidDrag),
    /// Text for our own app that has the keys, or for what is at a point.
    Paste {
        text: String,
        at: Option<Pos2>,
    },
    /// Something changed in Android that `bridges::refresh` finds out.
    AndroidChanged,
    /// `bridges::refresh` is done.
    Bridges,
    /// The user clicked on this notification of Linux in Android.
    Notice(u32),
    /// Another app shares something: see `shares`.
    Shared,
    /// This agent wants something: see `desktop::agents`.
    Agent(u32, Ask),
    /// The wireless video encoder needs a new frame even if nothing changed, or something in the bar
    /// did.
    WirelessRedraw,
}

static SENDER: OnceLock<(Sender<AppUserEvent>, AndroidAppWaker)> = OnceLock::new();

/// Tell the main loop something, from any thread.
pub fn send_event(event: AppUserEvent) {
    if let Some((events, waker)) = SENDER.get() {
        let _ = events.send(event);
        waker.wake();
    }
}

/// Have the main loop look for what a thread has for it.
pub fn wake() {
    if let Some((_, waker)) = SENDER.get() {
        waker.wake();
    }
}

/// How long Android waits for a frame at most. Its own animations wait along with it.
const LONGEST_FRAME: Duration = Duration::from_millis(500);

/// Where Android starts us: see `func_name` in the manifest.
#[no_mangle]
unsafe extern "C" fn on_create(activity: *mut ANativeActivity, state: *mut c_void, size: usize) {
    ANativeActivity_onCreate(activity, state, size);
    // That of `android-activity` returns before anything is drawn.
    (*(*activity).callbacks).onNativeWindowRedrawNeeded = Some(on_redraw_needed);
}

/// Android goes on once this returns: only then it turns the screen, for example, and until then
/// it shows a picture of how that was.
unsafe extern "C" fn on_redraw_needed(_: *mut ANativeActivity, _: *mut ANativeWindow) {
    let (drawn, wait) = mpsc::channel();
    send_event(AppUserEvent::Redraw(drawn));
    let _ = wait.recv_timeout(LONGEST_FRAME);
}

pub struct EventLoop {
    android_app: AndroidApp,
    user_events: Receiver<AppUserEvent>,
    /// The mouse is on the first or last row of the screen.
    at_edge: Cell<bool>,
}

impl EventLoop {
    pub fn new(android_app: AndroidApp) -> Self {
        let (events, user_events) = mpsc::channel();
        let _ = SENDER.set((events, android_app.create_waker()));
        Self {
            android_app,
            user_events,
            at_edge: Cell::default(),
        }
    }

    pub fn run(self, app: &mut PolarBearApp) -> ! {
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
                    MainEvent::WindowResized { .. } | MainEvent::ContentRectChanged { .. } => {
                        app.window_event(WindowEvent::Resized)
                    }
                    // The density may have changed, even when the size didn't, or there is a
                    // keyboard now.
                    MainEvent::ConfigChanged { .. } => {
                        app.window_event(WindowEvent::Resized);
                        bridges::refresh(&self.android_app, false);
                    }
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
            deadline = app.about_to_wait();
        }
    }

    /// `y` of the mouse, or `None` for a finger.
    fn notice_edge(&self, y: Option<f32>) {
        let height = self.android_app.native_window().map_or(0, |it| it.height());
        let at_edge = y.is_some_and(|y| y < 1.0 || y >= height as f32 - 1.0);
        if self.at_edge.replace(at_edge) != at_edge {
            call_java(&self.android_app, "FullScreen", "setMouseAtEdge", |_| {
                Ok(vec![at_edge.into()])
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
                let code = key.key_code();
                if is_for_android(code) {
                    // It may change the volume, and we show it.
                    system::refresh();
                    return InputStatus::Unhandled;
                }
                let pressed = key.action() == KeyAction::Down;
                if controllers::on_key(key.device_id(), code, pressed) {
                    return InputStatus::Handled;
                }
                // Android would leave the desktop.
                if code == Keycode::Back {
                    if !pressed {
                        app.window_event(WindowEvent::Back);
                    }
                    return InputStatus::Handled;
                }
                // Linux doesn't know all keys.
                let Some(scancode) = scancode(code, key.scan_code()) else {
                    return InputStatus::Unhandled;
                };
                // Repeats are up to the Linux side.
                let time = key.event_time() / 1_000_000;
                if key.repeat_count() == 0 && is_new_key(key.scan_code(), pressed, time) {
                    app.window_event(WindowEvent::Key { scancode, pressed });
                }
                InputStatus::Handled
            }
            InputEvent::MotionEvent(motion) => {
                // Samsung DeX reports its trackpad as a finger, but its source as a mouse.
                let pointer = motion.pointer_at_index(motion.pointer_index());
                if motion.source() == Source::Joystick {
                    let at = |axis| pointer.axis_value(Axis::from(axis as u32));
                    controllers::on_motion(motion.device_id(), array::from_fn(at));
                    return InputStatus::Handled;
                }
                let mouse = pointer.tool_type() != ToolType::Finger || is_mouse(motion);
                self.notice_edge(mouse.then(|| pointer.y()));
                if mouse {
                    on_mouse(motion, &pointer, app);
                    // Android shows a view's pointer icon only once the view has seen the mouse, and
                    // again only if it saw it leave and come back.
                    use MotionAction::{HoverEnter, HoverExit, HoverMove};
                    if matches!(motion.action(), HoverEnter | HoverMove | HoverExit) {
                        return InputStatus::Unhandled;
                    }
                } else {
                    on_touch(motion, WindowEvent::Touch, app);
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

fn on_mouse(motion: &MotionEvent, pointer: &Pointer, app: &mut PolarBearApp) {
    use MotionAction::{
        Cancel, Down, HoverExit, HoverMove, Move, PointerDown, PointerUp, Scroll, Up,
    };
    let action = motion.action();
    let state = motion.button_state();
    let touches = matches!(action, Down | Move | PointerDown);
    let lifts = matches!(action, Up | PointerUp | Cancel);
    let buttons = if is_mouse(motion) {
        // Without a button a mouse only hovers.
        match pointer.tool_type() {
            ToolType::Finger if state.0 == 0 && (touches || lifts) => {
                return on_touch(motion, WindowEvent::Touchpad, app);
            }
            // Not all clicks tell their button.
            _ if state.0 == 0 && touches => 1,
            _ => state.0 as i32,
        }
    } else if touches {
        // `MotionEvent.BUTTON_SECONDARY` and `BUTTON_PRIMARY`.
        if state.stylus_primary() || state.stylus_secondary() {
            2
        } else {
            1
        }
    } else if lifts || action == HoverMove {
        0
    } else if action == HoverExit {
        return app.window_event(WindowEvent::PenGone);
    } else {
        return;
    };
    if action == Cancel {
        // Android takes it away: that drops nothing.
        return app.user_event(AppUserEvent::ReleaseInput);
    }
    let scroll = |axis| match action {
        Scroll => pointer.axis_value(axis),
        _ => 0.0,
    };
    let mut send = |x, y, pen| {
        app.window_event(WindowEvent::Pointer(PointerEvent {
            at: vec2(x, y),
            screen: Some(PHONE),
            buttons,
            scroll: vec2(scroll(Axis::Hscroll), scroll(Axis::Vscroll)),
            pen,
        }))
    };
    let pen = |pressure: f32, tilt: f32, points_to: f32, time: i64| {
        let (sin, cos) = tilt.sin_cos();
        let lean = |by: f32| (by * sin).atan2(cos).to_degrees();
        Pen {
            eraser: pointer.tool_type() == ToolType::Eraser,
            pressure: pressure.min(1.0),
            tilt: vec2(lean(-points_to.sin()), lean(points_to.cos())),
            time: (time / 1_000_000) as u32,
        }
    };
    if is_mouse(motion) {
        send(pointer.x(), pointer.y(), None);
    } else {
        // All that happened since the last refresh, or quick lines would have corners.
        // `android-activity` hides that behind a `repr(transparent)`.
        let all: &event::MotionEvent = unsafe { &*(motion as *const MotionEvent).cast() };
        for past in all.history() {
            if let Some(it) = past.pointers().nth(pointer.pointer_index()) {
                let tilt = it.axis_value(event::Axis::Tilt);
                let pen = pen(it.pressure(), tilt, it.orientation(), past.event_time());
                send(it.x(), it.y(), Some(pen));
            }
        }
        let (tilt, time) = (pointer.axis_value(Axis::Tilt), motion.event_time());
        let pen = pen(pointer.pressure(), tilt, pointer.orientation(), time);
        send(pointer.x(), pointer.y(), Some(pen));
    }
    if !is_mouse(motion) && action == Up {
        app.window_event(WindowEvent::PenLifted);
    }
}

fn on_touch(motion: &MotionEvent, event: fn(Touch) -> WindowEvent, app: &mut PolarBearApp) {
    let phase = match motion.action() {
        MotionAction::Down | MotionAction::PointerDown => TouchPhase::Start,
        MotionAction::Up | MotionAction::PointerUp => TouchPhase::End,
        MotionAction::Move => TouchPhase::Move,
        MotionAction::Cancel => TouchPhase::Cancel,
        _ => return,
    };
    let mut send = |pointer: &Pointer| {
        app.window_event(event(Touch {
            phase,
            id: pointer.pointer_id(),
            at: pos2(pointer.x(), pointer.y()),
            time: (motion.event_time() / 1_000_000) as u32,
        }))
    };
    match phase {
        TouchPhase::Start | TouchPhase::End => {
            send(&motion.pointer_at_index(motion.pointer_index()))
        }
        TouchPhase::Move | TouchPhase::Cancel => {
            motion.pointers().for_each(|pointer| send(&pointer))
        }
    }
}
