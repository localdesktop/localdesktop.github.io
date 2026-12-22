use crate::android::app::event_loop::{Position, Touch, TouchPhase};
use crate::android::backend::wayland::{TouchMode, WaylandBackend};
use std::{collections::HashMap, time::Instant};

/// What touches mean on the desktop.
#[derive(Debug)]
pub enum Gesture {
    /// A finger landed. Which button it presses, if any, is only known later.
    Down(Position),
    /// The finger moved after a long press.
    Drag(Position),
    /// Fingers scrolled by this many pixels.
    Scroll {
        dx: f64,
        dy: f64,
    },
    Up {
        /// What the gesture had been resolved to when the last finger lifted.
        mode: TouchMode,
        position: Position,
    },
    Cancel,
    /// The trackpad moved the cursor by this many phone pixels.
    TrackpadMotion {
        dx: f64,
        dy: f64,
    },
    /// The last finger left the trackpad.
    TrackpadUp {
        mode: TouchMode,
        /// Most fingers down at once during the gesture.
        fingers: usize,
    },
}

/// `None` while the gesture is undecided.
pub fn resolve(touch: Touch, backend: &mut WaylandBackend) -> Option<Gesture> {
    if backend.is_trackpad() {
        on_trackpad(touch, backend)
    } else {
        on_screen(touch, backend)
    }
}

fn on_screen(touch: Touch, backend: &mut WaylandBackend) -> Option<Gesture> {
    let Touch {
        phase,
        id,
        position,
    } = touch;
    match phase {
        TouchPhase::Started => {
            backend.touch_points.insert(id, position);
            backend.scroll_centroid = Some(centroid(&backend.touch_points));

            if backend.touch_points.len() >= 2 {
                // A second finger is unambiguously a scroll, whatever the first one was doing.
                backend.touch_mode = TouchMode::Scroll;
                return None;
            }

            backend.touch_mode = TouchMode::Undecided;
            backend.touch_down = Some((position, Instant::now()));
            Some(Gesture::Down(position))
        }
        TouchPhase::Moved => {
            *backend.touch_points.get_mut(&id)? = position;

            if backend.touch_mode == TouchMode::Undecided && travelled_past_slop(backend, position)
            {
                backend.touch_mode = TouchMode::Scroll;
                // Start scrolling from here, so the slop the finger just used up doesn't
                // arrive as one jump.
                backend.scroll_centroid = Some(centroid(&backend.touch_points));
            }
            if backend.touch_mode == TouchMode::LongPress && travelled_past_slop(backend, position)
            {
                backend.touch_mode = TouchMode::Drag;
            }

            match backend.touch_mode {
                // Still deciding between a tap, a scroll and a long press: don't move the
                // cursor yet, or a scroll would drag it along.
                TouchMode::Undecided | TouchMode::LongPress | TouchMode::Move => None,
                TouchMode::Scroll => scroll(backend),
                TouchMode::Drag => Some(Gesture::Drag(position)),
            }
        }
        TouchPhase::Ended | TouchPhase::Cancelled => {
            // Unknown after the touch state was reset under a finger.
            backend.touch_points.remove(&id)?;
            if !backend.touch_points.is_empty() {
                // Don't lift the button while other fingers are still down; re-anchor the
                // centroid so the remaining fingers don't jump the scroll.
                backend.scroll_centroid = Some(centroid(&backend.touch_points));
                return None;
            }

            let mode = backend.touch_mode;
            backend.reset_touch_state();
            Some(match phase {
                TouchPhase::Cancelled => Gesture::Cancel,
                _ => Gesture::Up { mode, position },
            })
        }
    }
}

/// Scroll by how far the centroid moved, which is the finger itself when only one is down.
fn scroll(backend: &mut WaylandBackend) -> Option<Gesture> {
    let new = centroid(&backend.touch_points);
    let last = backend.scroll_centroid.replace(new)?;
    let (dx, dy) = (new.x - last.x, new.y - last.y);
    (dx != 0.0 || dy != 0.0).then_some(Gesture::Scroll { dx, dy })
}

/// The phone as a trackpad for the external monitor: one finger moves the cursor, taps click
/// (two fingers for a right click), two fingers scroll, and a long press starts a drag.
fn on_trackpad(touch: Touch, backend: &mut WaylandBackend) -> Option<Gesture> {
    let Touch {
        phase,
        id,
        position,
    } = touch;
    match phase {
        TouchPhase::Started => {
            backend.touch_points.insert(id, position);
            backend.touch_fingers = backend.touch_fingers.max(backend.touch_points.len());
            backend.scroll_centroid = Some(centroid(&backend.touch_points));
            if backend.touch_points.len() == 1 {
                backend.touch_mode = TouchMode::Undecided;
                backend.touch_down = Some((position, Instant::now()));
            } else if backend.touch_mode == TouchMode::LongPress {
                // Could still be a two-finger tap, until the fingers move together.
                backend.touch_mode = TouchMode::Undecided;
            }
            None
        }
        TouchPhase::Moved => {
            let last = std::mem::replace(backend.touch_points.get_mut(&id)?, position);

            if backend.touch_points.len() >= 2 {
                if backend.touch_mode != TouchMode::Scroll {
                    let anchor = backend.scroll_centroid?;
                    let now = centroid(&backend.touch_points);
                    if !past_slop(backend, anchor, now) {
                        return None;
                    }
                    backend.touch_mode = TouchMode::Scroll;
                    backend.scroll_centroid = Some(now);
                }
                return scroll(backend);
            }

            let past_slop = travelled_past_slop(backend, position);
            match backend.touch_mode {
                TouchMode::Undecided if past_slop => backend.touch_mode = TouchMode::Move,
                TouchMode::LongPress if past_slop => backend.touch_mode = TouchMode::Drag,
                TouchMode::Scroll => return scroll(backend),
                _ => {}
            }
            match backend.touch_mode {
                TouchMode::Move | TouchMode::Drag => Some(Gesture::TrackpadMotion {
                    dx: position.x - last.x,
                    dy: position.y - last.y,
                }),
                _ => None,
            }
        }
        TouchPhase::Ended | TouchPhase::Cancelled => {
            // Unknown after the touch state was reset under a finger.
            backend.touch_points.remove(&id)?;
            if !backend.touch_points.is_empty() {
                backend.scroll_centroid = Some(centroid(&backend.touch_points));
                return None;
            }

            let mode = backend.touch_mode;
            let fingers = backend.touch_fingers;
            backend.reset_touch_state();
            Some(match phase {
                TouchPhase::Cancelled => Gesture::Cancel,
                _ => Gesture::TrackpadUp { mode, fingers },
            })
        }
    }
}

/// Whether the finger has moved far enough from where it landed to stop being a tap.
fn travelled_past_slop(backend: &WaylandBackend, position: Position) -> bool {
    backend
        .touch_down
        .is_some_and(|(start, _)| past_slop(backend, start, position))
}

fn past_slop(backend: &WaylandBackend, from: Position, to: Position) -> bool {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    dx * dx + dy * dy > backend.touch_slop_px * backend.touch_slop_px
}

fn centroid(points: &HashMap<i32, Position>) -> Position {
    let n = points.len() as f64;
    let (x, y) = points
        .values()
        .fold((0.0, 0.0), |(x, y), p| (x + p.x, y + p.y));
    Position { x: x / n, y: y / n }
}
