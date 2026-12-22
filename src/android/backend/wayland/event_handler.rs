use std::{
    os::fd::{AsFd, AsRawFd, BorrowedFd},
    ptr::null_mut,
    sync::Arc,
    time::Instant,
};

use ndk_sys::{
    ALooper_addFd, ALooper_forThread, ALooper_wake, ALOOPER_EVENT_INPUT, ALOOPER_POLL_CALLBACK,
};

use super::{
    gestures::{self, Gesture},
    output_state::write_guest_output_state,
    screen,
    server::EVERYTHING,
    TouchMode, WaylandBackend,
};
use crate::android::{
    app::event_loop::{Position, WindowEvent, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT},
    clipboard,
    external_display::{self, PointerEvent},
    utils::{application_context::get_application_context, ndk},
};

/// External display pixels the cursor moves per phone pixel the finger moves.
const TRACKPAD_SPEED: f64 = 1.5;

/// How long until the finger that is down becomes a long press, if it still can.
fn long_press_at(backend: &WaylandBackend) -> Option<(Position, Instant)> {
    if backend.touch_mode != TouchMode::Undecided || backend.touch_points.len() != 1 {
        return None;
    }
    let (position, time) = backend.touch_down?;
    Some((position, time + backend.long_press_timeout))
}

/// Arm the long press once the finger has stayed put for `ViewConfiguration`'s timeout.
///
/// No button is sent here: moving afterwards starts a drag with the left button held, lifting
/// instead fires a right click. Called whenever the loop goes idle, which `idle` schedules for
/// the timeout.
fn poll_long_press(backend: &mut WaylandBackend) {
    let Some((position, at)) = long_press_at(backend) else {
        return;
    };
    if Instant::now() < at {
        return;
    }
    backend.touch_mode = TouchMode::LongPress;
    if !backend.trackpad {
        // Anchor the pointer where the finger landed, so a drag selects from there.
        backend.server.move_pointer(position.x, position.y);
    }
}

/// Let go of the button a drag is holding, if any.
fn end_drag(backend: &mut WaylandBackend) -> bool {
    let dragging = std::mem::take(&mut backend.dragging);
    if dragging {
        backend.server.button(BTN_LEFT, false);
    }
    dragging
}

pub fn handle(event: WindowEvent, backend: &mut WaylandBackend) {
    match event {
        // The surface was recreated, for example, so draw even if nothing changed.
        WindowEvent::Redraw => redraw(backend),
        WindowEvent::Key { scancode, pressed } => backend.server.key(scancode, pressed),
        WindowEvent::PointerMoved(position) => backend.server.move_pointer(position.x, position.y),
        WindowEvent::PointerButton { button, pressed } => {
            // Android tells which buttons are held after an event, so the one that was released
            // can be missing. If only one was held it must be that one, or it would stay held.
            let button = match backend.server.held_buttons() {
                [held] if !pressed => *held,
                _ => button,
            };
            backend.server.button(button, pressed);
        }
        WindowEvent::Wheel { x, y } => {
            end_drag(backend);
            // Android scrolls up with positive values, Wayland down.
            backend.server.wheel(x, -y);
        }
        WindowEvent::Resized => resize_desktop(backend),
        WindowEvent::Focused(true) => clipboard::on_focus(backend.android_app.clone()),
        WindowEvent::Focused(false) => release_input(backend),
        WindowEvent::Touch(touch) => {
            if let Some(gesture) = gestures::resolve(touch, backend) {
                on_gesture(gesture, backend);
            }
        }
    }
}

/// Android can interrupt a gesture without delivering its release or cancel event. Let go of the
/// buttons and keys that are held, so input works immediately when focus returns.
fn release_input(backend: &mut WaylandBackend) {
    end_drag(backend);
    backend.reset_touch_state();
    // The mouse and keyboard of an external display don't depend on the phone's focus.
    if !backend.trackpad {
        backend.external_buttons = 0;
        backend.server.release_all();
    }
}

fn click(backend: &mut WaylandBackend, button: u32) {
    backend.server.button(button, true);
    backend.server.button(button, false);
}

fn start_drag(backend: &mut WaylandBackend) {
    if !std::mem::replace(&mut backend.dragging, true) {
        backend.server.button(BTN_LEFT, true);
    }
}

fn on_gesture(gesture: Gesture, backend: &mut WaylandBackend) {
    match gesture {
        // Just move the cursor. Which button (if any) this sends is only known once the finger
        // moves, lifts, or sits still long enough to be a long press.
        Gesture::Down(position) => backend.server.move_pointer(position.x, position.y),
        Gesture::Drag(position) => {
            start_drag(backend);
            backend.server.move_pointer(position.x, position.y);
        }
        Gesture::Scroll { dx, dy } => {
            // A second finger can turn an in-progress drag into a scroll; drop the button the
            // drag was holding rather than scrolling with it down.
            end_drag(backend);
            // The content follows the finger, the way Android does.
            backend.server.scroll(-dx, -dy);
        }
        Gesture::Up { mode, position } => {
            // A scroll left the cursor where it was.
            if mode != TouchMode::Scroll || backend.dragging {
                backend.server.move_pointer(position.x, position.y);
            }
            if end_drag(backend) {
                return;
            }
            match mode {
                TouchMode::Undecided => click(backend, BTN_LEFT),
                // Held still, then lifted without moving: a context menu, as on Android.
                TouchMode::LongPress => click(backend, BTN_RIGHT),
                // A scroll consumed the gesture; nothing to click.
                TouchMode::Scroll | TouchMode::Drag | TouchMode::Move => {}
            }
        }
        Gesture::Cancel => {
            end_drag(backend);
        }
        Gesture::TrackpadMotion { dx, dy } => {
            if backend.touch_mode == TouchMode::Drag {
                start_drag(backend);
            }
            let (x, y) = backend.server.pointer();
            move_cursor(backend, x + dx * TRACKPAD_SPEED, y + dy * TRACKPAD_SPEED);
        }
        Gesture::TrackpadUp { mode, fingers } => {
            if end_drag(backend) {
                return;
            }
            match (mode, fingers) {
                (TouchMode::Undecided, 1) => click(backend, BTN_LEFT),
                (TouchMode::Undecided, 2) | (TouchMode::LongPress, 1) => click(backend, BTN_RIGHT),
                (TouchMode::Undecided, _) => click(backend, BTN_MIDDLE),
                _ => {}
            }
        }
    }
}

/// Move the cursor on the external display, but not off it.
fn move_cursor(backend: &mut WaylandBackend, x: f64, y: f64) {
    let (width, height) = backend.server.size();
    let x = x.clamp(0.0, (width - 1).max(0) as f64);
    let y = y.clamp(0.0, (height - 1).max(0) as f64);
    backend.server.move_pointer(x, y);
}

/// Size the desktop to the external display, or to the phone's window less what the Android
/// keyboard covers of it, and draw it again.
pub fn resize_desktop(backend: &mut WaylandBackend) {
    let external = external_display::with_surface(|surface| {
        surface.map(|surface| (surface.size, surface.density_dpi))
    });
    let window = || {
        let window = backend.android_app.native_window()?;
        let height = window.height() - backend.keyboard_inset;
        Some((
            (window.width(), height.max(1)),
            ndk::density_dpi(&backend.android_app),
        ))
    };
    if let Some((size, density_dpi)) = external.or_else(window) {
        let scale = (density_dpi as f64 / ndk::BASELINE_DPI).round().max(1.0);
        let touch_keyboard =
            external.is_none() && !get_application_context().local_config.android_keyboard;
        write_guest_output_state(size.0, size.1, scale as i32, touch_keyboard);
        backend.server.resize(size, scale, external.is_some());
    }
    redraw(backend);
}

/// Draw to the external display if one is connected, otherwise back to the phone's screen.
pub fn on_external_display(backend: &mut WaylandBackend) {
    let connected = external_display::with_surface(|surface| surface.is_some());
    let switched = connected != backend.trackpad;
    // What was held can't be released from the other screen.
    backend.trackpad = false;
    release_input(backend);
    backend.trackpad = connected;
    resize_desktop(backend);
    if connected && switched {
        let (width, height) = backend.server.size();
        move_cursor(backend, width as f64 / 2.0, height as f64 / 2.0);
    }
}

fn redraw(backend: &mut WaylandBackend) {
    if let Some(window) = backend
        .android_app
        .native_window()
        .filter(|_| backend.trackpad)
    {
        // The phone's screen is a blank trackpad; `TrackpadControls` draws its outline on top.
        screen::show(&window, EVERYTHING, None, None);
    }
    backend.server.redraw();
    backend.drawn_since_refresh = false;
}

/// The Android keyboard on the phone's screen now covers its bottom `inset` pixels: fit the
/// desktop above it, as Android apps do, so the text field being typed into stays in sight.
pub fn set_keyboard_inset(backend: &mut WaylandBackend, inset: i32) {
    if std::mem::replace(&mut backend.keyboard_inset, inset) != inset && !backend.trackpad {
        resize_desktop(backend);
    }
}

/// A mouse on the external display, or one plugged into the phone: it moves the cursor, and its
/// buttons and wheel go straight to the desktop.
pub fn on_external_pointer(backend: &mut WaylandBackend, event: PointerEvent) {
    if event.relative {
        // Mouse counts, scaled up on monitors larger than 1080p so crossing them is no chore.
        let speed = (backend.server.size().0 as f64 / 1920.0).max(1.0);
        let (x, y) = backend.server.pointer();
        move_cursor(backend, x + event.x * speed, y + event.y * speed);
    } else {
        move_cursor(backend, event.x, event.y);
    }

    // `MotionEvent.BUTTON_PRIMARY`, `BUTTON_SECONDARY` and `BUTTON_TERTIARY`.
    for (mask, button) in [(1, BTN_LEFT), (2, BTN_RIGHT), (4, BTN_MIDDLE)] {
        if (backend.external_buttons ^ event.buttons) & mask != 0 {
            backend.server.button(button, event.buttons & mask != 0);
        }
    }
    backend.external_buttons = event.buttons;

    if event.scroll_x != 0.0 || event.scroll_y != 0.0 {
        backend.server.wheel(event.scroll_x, -event.scroll_y);
    }
}

/// All events are handled: answer clients, draw what they changed, and return when something next
/// needs attention, if nothing else happens.
pub fn idle(backend: &mut WaylandBackend) -> Option<Instant> {
    accept_clients(backend);
    if let Err(error) = backend.display.dispatch_clients(&mut backend.server) {
        log::error!("Failed to dispatch Wayland clients: {error}");
    }
    poll_long_press(backend);

    let window = backend.android_app.native_window();
    let refreshed = backend.frame_clock.tick();
    // While there is nothing to draw to, clients get no frame callbacks and stop drawing.
    if window.is_some() || backend.trackpad {
        if refreshed {
            backend.drawn_since_refresh = false;
        }
        if !backend.drawn_since_refresh {
            if let Some((area, desktop, cursor)) = backend.server.picture() {
                backend.drawn_since_refresh = true;
                if backend.trackpad {
                    external_display::with_surface(|surface| {
                        if let Some(surface) = surface {
                            screen::show(&surface.window, area, desktop, cursor);
                        }
                    });
                } else if let Some(window) = &window {
                    screen::show(window, area, desktop, cursor);
                }
            }
        }
        if refreshed {
            backend.server.refreshed();
        }
        if backend.server.awaits_frame() || backend.drawn_since_refresh {
            if window.is_some() {
                backend.frame_clock.request();
            } else {
                let time =
                    external_display::with_surface(|surface| surface.map(|it| it.frame_time));
                backend.frame_clock.request_after(time.unwrap_or_default());
            }
        }
    }

    if let Err(error) = backend.display.flush_clients() {
        log::warn!("Failed to flush Wayland clients: {error}");
    }
    wake_for(backend.listener.as_fd());
    wake_for(backend.display.backend().poll_fd());

    let long_press = long_press_at(backend).map(|(_, at)| at);
    let frame = backend.frame_clock.deadline();
    long_press.into_iter().chain(frame).min()
}

fn accept_clients(backend: &mut WaylandBackend) {
    loop {
        let client = match backend.listener.accept() {
            Ok(Some(stream)) => backend.display.handle().insert_client(stream, Arc::new(())),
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
