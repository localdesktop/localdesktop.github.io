use crate::android::{
    accessibility,
    app::event_loop::{EventLoopProxy, Position, WindowEvent, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT},
    backend::wayland::{
        compositor::{send_frames_surface_tree, ClientState, State},
        gestures::{self, Gesture},
        hardware_buffer, write_guest_output_state, Compositor, FrameClock, TouchMode,
        WaylandBackend, WaylandWatcher,
    },
    clipboard,
    external_display::PointerEvent,
    utils::{application_context::get_application_context, ndk},
};
use smithay::backend::input::{Axis, AxisSource, ButtonState, KeyState};
use smithay::backend::renderer::element::solid::SolidColorRenderElement;
use smithay::backend::renderer::element::surface::{
    render_elements_from_surface_tree, WaylandSurfaceRenderElement,
};
use smithay::backend::renderer::element::texture::TextureRenderElement;
use smithay::backend::renderer::element::{render_elements, Id, Kind};
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::utils::{draw_render_elements, CommitCounter};
use smithay::backend::renderer::{Color32F, Frame, Renderer};
use smithay::input::keyboard::FilterResult;
use smithay::input::pointer::{self, CursorImageStatus, CursorImageSurfaceData};
use smithay::output::{Mode, Scale};
use smithay::utils::{Physical, Point, Rectangle, Size, Transform, SERIAL_COUNTER};
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::xdg::ToplevelSurface;
use std::collections::HashSet;
use std::os::fd::AsFd;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// External display pixels the cursor moves per phone pixel the finger moves.
const TRACKPAD_SPEED: f64 = 1.5;
/// What the phone shows while it is a trackpad.
const TRACKPAD_COLOR: Color32F = Color32F::new(0.0, 0.0, 0.0, 1.0);
/// Pixels a wheel notch scrolls, as libinput reports for a mouse wheel.
const WHEEL_STEP: f64 = 15.0;

/// Physical pointer buttons currently held by Android.
///
/// Android's `button_state()` describes the state *after* an event. On some devices a button
/// release is therefore delivered with an empty mask and arrives here as a left-button
/// release. Retaining the compositor-side state lets us reconcile that malformed release with
/// the one button that is actually held, preventing a permanent Wayland pointer grab.
static PRESSED_POINTER_BUTTONS: LazyLock<Mutex<HashSet<u32>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

/**
 * As we currently use Xwayland, there is only 1 surface
 */
fn get_surface(state: &State) -> Option<ToplevelSurface> {
    state
        .xdg_shell_state
        .toplevel_surfaces()
        .iter()
        .next()
        .cloned()
}

fn pointer_focus(
    state: &State,
) -> Option<(
    smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    Point<f64, smithay::utils::Logical>,
)> {
    get_surface(state).map(|surface| (surface.wl_surface().clone(), (0f64, 0f64).into()))
}

fn emit_pointer_motion(compositor: &mut Compositor, x: f64, y: f64, time: u32) {
    let pointer = compositor.pointer.clone();
    let state = &mut compositor.state;
    if let Some(focus) = pointer_focus(state) {
        let serial = SERIAL_COUNTER.next_serial();
        // For Xwayland (see `State`). labwc moves the cursor by this too, in its own scaled
        // pixels, so the position comes last or the cursor would overshoot.
        let delta = (Point::from((x, y)) - pointer.current_location()).downscale(state.scale);
        pointer.relative_motion(
            state,
            Some(focus.clone()),
            &pointer::RelativeMotionEvent {
                delta,
                delta_unaccel: delta,
                utime: time as u64 * 1000,
            },
        );
        pointer.motion(
            state,
            Some(focus),
            &pointer::MotionEvent {
                location: (x, y).into(),
                serial,
                time,
            },
        );
        pointer.frame(state);
    }
}

fn focus_keyboard(compositor: &mut Compositor) {
    let state = &mut compositor.state;
    if let Some(surface) = get_surface(state) {
        compositor.keyboard.set_focus(
            state,
            Some(surface.wl_surface().clone()),
            SERIAL_COUNTER.next_serial().into(),
        );
    }
}

fn emit_pointer_button(compositor: &mut Compositor, button: u32, state: ButtonState, time: u32) {
    let pointer = compositor.pointer.clone();
    let compositor_state = &mut compositor.state;
    pointer.button(
        compositor_state,
        &pointer::ButtonEvent {
            button,
            state,
            serial: SERIAL_COUNTER.next_serial(),
            time,
        },
    );
    pointer.frame(compositor_state);
}

/// Press a button. Also moves keyboard focus to the surface under the pointer.
fn emit_pointer_press(compositor: &mut Compositor, button: u32, time: u32) {
    focus_keyboard(compositor);
    emit_pointer_button(compositor, button, ButtonState::Pressed, time);
}

/// Release a button.
fn emit_pointer_release(compositor: &mut Compositor, button: u32, time: u32) {
    emit_pointer_button(compositor, button, ButtonState::Released, time);
}

/// Release every physical pointer button known to be held.
fn release_physical_pointer_buttons(compositor: &mut Compositor, time: u32) {
    let buttons = {
        let mut pressed = PRESSED_POINTER_BUTTONS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pressed.drain().collect::<Vec<_>>()
    };

    for button in buttons {
        emit_pointer_button(compositor, button, ButtonState::Released, time);
    }
}

/// Reconcile an Android button event with the compositor's known button state.
fn reconcile_pointer_button(button: u32, state: ButtonState) -> u32 {
    let mut pressed = PRESSED_POINTER_BUTTONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    match state {
        ButtonState::Pressed => {
            pressed.insert(button);
            button
        }
        ButtonState::Released => {
            let resolved = if pressed.contains(&button) {
                button
            } else if pressed.len() == 1 {
                // Android reports an empty post-release mask on several devices, which arrives
                // as BTN_LEFT, so use the sole held button as the real release target.
                *pressed.iter().next().expect("set length was checked")
            } else {
                button
            };
            pressed.remove(&resolved);
            resolved
        }
    }
}

/// A full tap: move to the location, then a press immediately followed by a release.
fn emit_pointer_click(compositor: &mut Compositor, button: u32, x: f64, y: f64, time: u32) {
    emit_pointer_motion(compositor, x, y, time);
    emit_pointer_press(compositor, button, time);
    emit_pointer_release(compositor, button, time);
}

/// How long until the finger that is down becomes a long press, if it still can.
fn long_press_remaining(backend: &WaylandBackend) -> Option<Duration> {
    if backend.touch_mode != TouchMode::Undecided || backend.touch_points.len() != 1 {
        return None;
    }
    let down_time = backend.touch_down_time?;
    let now = backend.now_ms();
    let deadline = down_time + backend.long_press_timeout_ms;
    Some(Duration::from_millis(deadline.saturating_sub(now)))
}

/// Arm the long press once the finger has stayed put for `ViewConfiguration`'s timeout.
///
/// No button is sent here: moving afterwards starts a drag with the left button held, lifting
/// instead fires a right click. Called whenever the loop goes idle, which `idle` schedules for
/// the timeout.
fn poll_long_press(backend: &mut WaylandBackend) {
    if long_press_remaining(backend) != Some(Duration::ZERO) {
        return;
    }
    let Some(down_position) = backend.touch_down_position else {
        return;
    };
    let now = backend.now_ms();

    backend.touch_mode = TouchMode::LongPress;
    if backend.is_trackpad() {
        return;
    }
    // Anchor the pointer where the finger landed, so a drag selects from there.
    emit_pointer_motion(
        &mut backend.compositor,
        down_position.x,
        down_position.y,
        now as u32,
    );
}

/// Turn a mouse wheel by this many notches.
fn emit_wheel(compositor: &mut Compositor, x: f64, y: f64, time: u32) {
    // Android scrolls up with positive values, Wayland down.
    let mut frame = pointer::AxisFrame::new(time).source(AxisSource::Wheel);
    for (axis, notches) in [(Axis::Horizontal, x), (Axis::Vertical, -y)] {
        if notches != 0.0 {
            frame = frame
                .value(axis, notches * WHEEL_STEP)
                .v120(axis, (notches * 120.0) as i32);
        }
    }
    emit_axis(compositor, frame);
}

fn emit_axis(compositor: &mut Compositor, frame: pointer::AxisFrame) {
    let pointer = compositor.pointer.clone();
    pointer.axis(&mut compositor.state, frame);
    pointer.frame(&mut compositor.state);
}

/// Let go of the button a drag is holding, if any.
fn end_drag(backend: &mut WaylandBackend, time: u32) -> bool {
    let dragging = std::mem::take(&mut backend.pointer_pressed);
    if dragging {
        emit_pointer_release(&mut backend.compositor, BTN_LEFT, time);
    }
    dragging
}

pub fn handle(event: WindowEvent, backend: &mut WaylandBackend) {
    let time = backend.now_ms() as u32;
    match event {
        WindowEvent::Redraw => {
            if backend.is_trackpad() {
                paint_trackpad(backend);
            }
            // Requested by the OS (e.g. the surface was recreated), so draw even without damage.
            backend.compositor.state.render_pending = true;
            backend.rendered_since_vsync = false;
            schedule_frame(backend);
        }
        WindowEvent::Key { scancode, pressed } => {
            let compositor = &mut backend.compositor;
            compositor.keyboard.input::<(), _>(
                &mut compositor.state,
                // XKB key codes are evdev's plus 8.
                (scancode + 8).into(),
                if pressed {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                },
                SERIAL_COUNTER.next_serial(),
                time,
                |_, _, _| FilterResult::Forward,
            );
        }
        WindowEvent::PointerMoved(position) => {
            emit_pointer_motion(&mut backend.compositor, position.x, position.y, time);
        }
        WindowEvent::PointerButton { button, pressed } => {
            let state = if pressed {
                ButtonState::Pressed
            } else {
                ButtonState::Released
            };
            let button = reconcile_pointer_button(button, state);
            focus_keyboard(&mut backend.compositor);
            emit_pointer_button(&mut backend.compositor, button, state, time);
        }
        WindowEvent::Wheel { x, y } => {
            end_drag(backend, time);
            emit_wheel(&mut backend.compositor, x, y, time);
        }
        // The desktop is on the external display, so the phone's own window doesn't size it.
        WindowEvent::Resized { .. } if backend.is_trackpad() => paint_trackpad(backend),
        WindowEvent::Resized { width, height } => {
            backend.guest_scale_factor = ndk::scale_factor(&backend.android_app);
            resize_desktop(backend, (width, height).into());
        }
        WindowEvent::Focused(true) => clipboard::on_focus(backend.android_app.clone()),
        WindowEvent::Focused(false) => {
            // Android can interrupt a gesture without delivering its release/cancel event.
            // Unwind both synthesized touch drags and physical mouse grabs before the app is
            // backgrounded so input works immediately when focus returns.
            end_drag(backend, time);
            release_physical_pointer_buttons(&mut backend.compositor, time);
            backend.reset_touch_state();
        }
        WindowEvent::Touch(touch) => {
            if let Some(gesture) = gestures::resolve(touch, backend) {
                on_gesture(gesture, backend);
            }
        }
    }
}

fn on_gesture(gesture: Gesture, backend: &mut WaylandBackend) {
    let time = backend.now_ms() as u32;
    match gesture {
        // Just move the cursor. Which button (if any) this sends is only known once the finger
        // moves, lifts, or sits still long enough to be a long press.
        Gesture::Down(position) => {
            emit_pointer_motion(&mut backend.compositor, position.x, position.y, time);
        }
        Gesture::Drag(position) => {
            if !backend.pointer_pressed {
                emit_pointer_press(&mut backend.compositor, BTN_LEFT, time);
                backend.pointer_pressed = true;
            }
            emit_pointer_motion(&mut backend.compositor, position.x, position.y, time);
        }
        Gesture::Scroll { dx, dy } => {
            // A second finger can turn an in-progress drag into a scroll; drop the button the
            // drag was holding rather than scrolling with it down.
            end_drag(backend, time);
            // The content follows the finger, the way Android does.
            let mut frame = pointer::AxisFrame::new(time).source(AxisSource::Continuous);
            for (axis, delta) in [(Axis::Horizontal, dx), (Axis::Vertical, dy)] {
                frame = match delta {
                    0.0 => frame.stop(axis),
                    _ => frame.value(axis, -delta),
                };
            }
            emit_axis(&mut backend.compositor, frame);
        }
        Gesture::Up { mode, position } => {
            let Position { x, y } = position;
            if backend.pointer_pressed {
                emit_pointer_motion(&mut backend.compositor, x, y, time);
                end_drag(backend, time);
                return;
            }
            let button = match mode {
                TouchMode::Undecided => BTN_LEFT,
                // Held still, then lifted without moving: a context menu, as on Android.
                TouchMode::LongPress => BTN_RIGHT,
                // A scroll consumed the gesture; nothing to click.
                TouchMode::Scroll | TouchMode::Drag | TouchMode::Move => return,
            };
            emit_pointer_click(&mut backend.compositor, button, x, y, time);
        }
        Gesture::Cancel => {
            end_drag(backend, time);
        }
        Gesture::TrackpadMotion { dx, dy } => {
            if backend.touch_mode == TouchMode::Drag && !backend.pointer_pressed {
                emit_pointer_press(&mut backend.compositor, BTN_LEFT, time);
                backend.pointer_pressed = true;
            }
            let size = backend.compositor.state.size;
            let cursor = &mut backend.cursor_position;
            cursor.x = (cursor.x + dx * TRACKPAD_SPEED).clamp(0.0, (size.w - 1).max(0) as f64);
            cursor.y = (cursor.y + dy * TRACKPAD_SPEED).clamp(0.0, (size.h - 1).max(0) as f64);
            let cursor = backend.cursor_position;
            emit_pointer_motion(&mut backend.compositor, cursor.x, cursor.y, time);
            backend.compositor.state.render_pending = true;
            schedule_frame(backend);
        }
        Gesture::TrackpadUp { mode, fingers } => {
            if end_drag(backend, time) {
                return;
            }
            let cursor = backend.cursor_position;
            let button = match (mode, fingers) {
                (TouchMode::Undecided, 1) => BTN_LEFT,
                (TouchMode::Undecided, 2) | (TouchMode::LongPress, 1) => BTN_RIGHT,
                (TouchMode::Undecided, _) => BTN_MIDDLE,
                _ => return,
            };
            emit_pointer_click(&mut backend.compositor, button, cursor.x, cursor.y, time);
        }
    }
}

/// Size the desktop to the phone's window, less what the Android keyboard covers of it.
fn resize_desktop(backend: &mut WaylandBackend, window: Size<i32, Physical>) {
    let size: Size<i32, Physical> = (window.w, (window.h - backend.keyboard_inset).max(1)).into();
    backend.compositor.state.size = (size.w, size.h).into();

    if let Some(output) = &backend.compositor.output {
        output.change_current_state(
            Some(Mode {
                size: size.into(),
                refresh: backend.refresh_millihz,
            }),
            Some(Transform::Normal),
            Some(Scale::Integer(1)),
            Some((0, 0).into()),
        );
    }

    let guest_scale = backend.guest_scale_factor.round().max(1.0) as i32;
    backend.compositor.state.scale = guest_scale as f64;
    let touch_keyboard = !get_application_context().local_config.android_keyboard;
    write_guest_output_state(size.w, size.h, guest_scale, touch_keyboard);

    if let Some(surface) = get_surface(&backend.compositor.state) {
        surface.xdg_toplevel().configure(size.w, size.h, vec![]);
    }

    backend.compositor.state.render_pending = true;
    schedule_frame(backend);
}

/// Show the phone's screen as a blank trackpad; `TrackpadControls` draws its outline on top.
pub fn paint_trackpad(backend: &mut WaylandBackend) {
    if let Some(graphics) = backend.graphic_renderer.as_mut() {
        if let Err(error) = graphics.paint_window(TRACKPAD_COLOR) {
            log::warn!("Failed to paint the trackpad: {error}");
        }
    }
}

/// The Android keyboard on the phone's screen now covers its bottom `inset` pixels: fit the
/// desktop above it, as Android apps do, so the text field being typed into stays in sight.
pub fn set_keyboard_inset(backend: &mut WaylandBackend, inset: i32) {
    if inset == backend.keyboard_inset {
        return;
    }
    backend.keyboard_inset = inset;
    if backend.is_trackpad() {
        return;
    }
    let window = match &backend.graphic_renderer {
        Some(graphics) => graphics.window_size(),
        None => return,
    };
    resize_desktop(backend, window);
}

/// A mouse on the external display, or one plugged into the phone: it moves the cursor, and its
/// buttons and wheel go straight to the desktop.
pub fn on_external_pointer(backend: &mut WaylandBackend, event: PointerEvent) {
    let time = event.time_ms as u32;
    let size = backend.compositor.state.size;
    let (x, y) = if event.relative {
        // Mouse counts, scaled up on monitors larger than 1080p so crossing them is no chore.
        let speed = (size.w as f64 / 1920.0).max(1.0);
        let cursor = backend.cursor_position;
        (cursor.x + event.x * speed, cursor.y + event.y * speed)
    } else {
        (event.x, event.y)
    };
    backend.cursor_position = (
        x.clamp(0.0, (size.w - 1).max(0) as f64),
        y.clamp(0.0, (size.h - 1).max(0) as f64),
    )
        .into();
    let cursor = backend.cursor_position;
    emit_pointer_motion(&mut backend.compositor, cursor.x, cursor.y, time);

    // `MotionEvent.BUTTON_PRIMARY`, `BUTTON_SECONDARY` and `BUTTON_TERTIARY`.
    for (mask, button) in [(1, BTN_LEFT), (2, BTN_RIGHT), (4, BTN_MIDDLE)] {
        let was = backend.external_buttons & mask != 0;
        let is = event.buttons & mask != 0;
        if is && !was {
            emit_pointer_press(&mut backend.compositor, button, time);
        } else if was && !is {
            emit_pointer_release(&mut backend.compositor, button, time);
        }
    }
    backend.external_buttons = event.buttons;

    if event.scroll_x != 0.0 || event.scroll_y != 0.0 {
        emit_wheel(
            &mut backend.compositor,
            event.scroll_x,
            event.scroll_y,
            time,
        );
    }

    backend.compositor.state.render_pending = true;
    schedule_frame(backend);
}

/// Start waking up for client requests and display refreshes instead of polling every frame.
pub fn start_frame_loop(backend: &mut WaylandBackend, proxy: &EventLoopProxy) {
    if backend.watcher.is_none() {
        let compositor = &mut backend.compositor;
        let fds = [
            compositor.display.backend().poll_fd().try_clone_to_owned(),
            compositor.listener.as_fd().try_clone_to_owned(),
        ]
        .into_iter()
        .collect::<Result<Vec<_>, _>>();
        match fds {
            Ok(fds) => backend.watcher = Some(WaylandWatcher::spawn(fds, proxy.clone())),
            Err(error) => log::error!("Failed to watch the Wayland sockets: {error}"),
        }
    }
    if backend.frame_clock.is_none() {
        backend.frame_clock = Some(FrameClock::new(proxy.clone(), backend.refresh_millihz));
    }
}

/// Accept new clients and handle their requests, then draw whatever they committed.
pub fn dispatch_clients(backend: &mut WaylandBackend) {
    let compositor = &mut backend.compositor;
    loop {
        match compositor.listener.accept() {
            Ok(Some(stream)) => match compositor
                .display
                .handle()
                .insert_client(stream, Arc::new(ClientState::default()))
            {
                Ok(client) => compositor.clients.push(client),
                Err(error) => log::error!("Failed to insert Wayland client: {error}"),
            },
            Ok(None) => break,
            Err(error) => {
                log::error!("Failed to accept Wayland client: {error}");
                break;
            }
        }
    }
    if let Err(error) = compositor.display.dispatch_clients(&mut compositor.state) {
        log::error!("Failed to dispatch Wayland clients: {error}");
    }
    if let Some(watcher) = &backend.watcher {
        watcher.rearm();
    }
    schedule_frame(backend);
}

/// The display is about to refresh: draw what arrived since the last frame and let clients
/// start on their next one.
pub fn on_vsync(backend: &mut WaylandBackend) {
    if let Some(clock) = backend.frame_clock.as_mut() {
        clock.ticked();
    }
    backend.rendered_since_vsync = false;
    if !backend.can_render() {
        return;
    }

    if backend.compositor.state.render_pending {
        render_frame(backend);
    }

    let compositor = &mut backend.compositor;
    if compositor.state.frame_pending {
        compositor.state.frame_pending = false;
        let time = compositor.start_time.elapsed().as_millis() as u32;
        for surface in compositor.state.xdg_shell_state.toplevel_surfaces() {
            send_frames_surface_tree(surface.wl_surface(), time);
        }
        if let CursorImageStatus::Surface(surface) = &compositor.state.cursor_image {
            send_frames_surface_tree(surface, time);
        }
    }

    schedule_frame(backend);
}

/// Called when the event loop runs out of events: deliver what input produced, and return when
/// something next needs attention.
pub fn idle(backend: &mut WaylandBackend) -> Option<Instant> {
    poll_long_press(backend);

    if let Some(deadline) = backend.frame_clock.as_ref().and_then(FrameClock::deadline) {
        if Instant::now() >= deadline {
            on_vsync(backend);
        }
    }

    if let Err(error) = backend.compositor.display.flush_clients() {
        log::warn!("Failed to flush Wayland clients: {error}");
    }

    let long_press = long_press_remaining(backend).map(|remaining| Instant::now() + remaining);
    let frame = backend.frame_clock.as_ref().and_then(FrameClock::deadline);
    long_press.into_iter().chain(frame).min()
}

/// Draw new content right away unless a frame already went out for this refresh, and keep
/// vsync ticking while anything is left for it.
fn schedule_frame(backend: &mut WaylandBackend) {
    // While hidden without an external/wireless display, clients get no frame callbacks and stop drawing.
    if !backend.can_render() {
        return;
    }
    if backend.compositor.state.render_pending && !backend.rendered_since_vsync {
        render_frame(backend);
    }

    let prefer_timer = !backend.window_visible();
    let state = &backend.compositor.state;
    if state.render_pending || state.frame_pending {
        if let Some(clock) = backend.frame_clock.as_mut() {
            clock.request(prefer_timer);
        }
    }
}

fn render_frame(backend: &mut WaylandBackend) {
    match render(backend) {
        Ok(()) => {
            backend.compositor.state.render_pending = false;
            backend.rendered_since_vsync = true;
        }
        Err(error) => {
            log::error!("Redraw failed; dropping renderer until next resume: {error}");
            backend.graphic_renderer = None;
            accessibility::set_runtime_active(false);
        }
    }
}

render_elements! {
    SurfaceElement<=GlesRenderer>;
    HardwareBuffer=TextureRenderElement<GlesTexture>,
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Solid=SolidColorRenderElement,
}

fn render(backend: &mut WaylandBackend) -> Result<(), String> {
    let Some(graphics) = backend.graphic_renderer.as_mut() else {
        return Ok(());
    };

    let size = graphics.output_size();
    let damage = Rectangle::from_size(size);
    let display = graphics.egl_display();
    let trackpad = graphics.external_surface().is_some();
    {
        let (renderer, mut framebuffer) = graphics
            .bind()
            .map_err(|error| format!("Failed to bind EGL surface: {error}"))?;

        // Elements are drawn front to back, so the cursor goes first.
        let mut elements = Vec::new();
        if trackpad {
            let position = backend.cursor_position.to_physical(1.0).to_i32_round();
            match &backend.compositor.state.cursor_image {
                CursorImageStatus::Surface(surface) => {
                    let hotspot = with_states(surface, |states| {
                        states
                            .data_map
                            .get::<CursorImageSurfaceData>()
                            .map(|data| data.lock().unwrap().hotspot)
                    })
                    .unwrap_or_default();
                    elements.extend(
                        render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<_>>(
                            renderer,
                            surface,
                            position - hotspot.to_physical(1),
                            1.0,
                            1.0,
                            Kind::Cursor,
                        )
                        .into_iter()
                        .map(SurfaceElement::Surface),
                    );
                }
                // The client didn't provide an image; a small square at least shows where it is.
                CursorImageStatus::Named(_) => {
                    elements.push(SurfaceElement::Solid(SolidColorRenderElement::new(
                        Id::new(),
                        Rectangle::new(position, (8, 8).into()),
                        CommitCounter::default(),
                        Color32F::new(1.0, 1.0, 1.0, 1.0),
                        Kind::Cursor,
                    )));
                }
                CursorImageStatus::Hidden => {}
            }
        }
        let mut from_hardware_buffers = Vec::new();
        for surface in backend.compositor.state.xdg_shell_state.toplevel_surfaces() {
            let surface = surface.wl_surface();
            if let Some(element) = hardware_buffer::render_element(renderer, display, surface) {
                elements.push(SurfaceElement::HardwareBuffer(element));
                from_hardware_buffers.push(surface.clone());
                continue;
            }
            elements.extend(
                render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<_>>(
                    renderer,
                    surface,
                    (0, 0),
                    1.0,
                    1.0,
                    Kind::Unspecified,
                )
                .into_iter()
                .map(SurfaceElement::Surface),
            );
        }

        let mut frame = renderer
            .render(&mut framebuffer, size, Transform::Flipped180)
            .map_err(|error| format!("Failed to render frame: {error:?}"))?;
        frame
            .clear(Color32F::new(0.0, 0.0, 0.0, 1.0), &[damage])
            .map_err(|error| format!("Failed to clear frame: {error:?}"))?;
        draw_render_elements(&mut frame, 1.0, &elements, &[damage])
            .map_err(|error| format!("Failed to draw render elements: {error:?}"))?;
        // We rely on the nested compositor to do the sync for us.
        let _ = frame
            .finish()
            .map_err(|error| format!("Failed to finish frame: {error:?}"))?;
        hardware_buffer::frame_submitted(display, &from_hardware_buffers);
    }

    graphics
        .submit(Some(&[damage]))
        .map_err(|error| format!("Failed to submit frame: {error}"))?;

    Ok(())
}
