//! What touches mean to Linux apps, few of which understand touches themselves.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use android_activity::AndroidApp;
use egui::{Pos2, TouchPhase, Vec2};

use crate::android::utils::ndk::touch_limits;

/// What the fingers currently on screen are doing, following Android's gesture conventions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TouchMode {
    /// Still within touch slop and the long-press timeout: could become anything.
    #[default]
    Undecided,
    /// Moved past touch slop before the long press fired.
    Scroll,
    /// Two fingers moved apart or together.
    Pinch,
    /// As a trackpad: three fingers moved sideways.
    Swipe,
    /// As a trackpad: one finger moved past touch slop, so it moves the cursor.
    Move,
    /// Long-press timeout elapsed without moving; no button sent yet.
    LongPress,
    /// Moved after a long press: left button held down.
    Drag,
}

pub enum Gesture {
    /// A finger landed. Which button it presses, if any, is only known later.
    Down(Pos2),
    /// The finger moved after a long press.
    Drag(Pos2),
    /// Fingers scrolled this far, on the screen or on a touchpad.
    Scroll {
        by: Vec2,
        on_pad: bool,
    },
    /// The distance of the fingers grew by this factor.
    Pinch(f32),
    /// To the virtual desktop that is this many to the right.
    Swipe(isize),
    /// The last finger lifted.
    Up {
        /// What the gesture had been resolved to by then.
        mode: TouchMode,
        at: Pos2,
        /// Most fingers down at once.
        fingers: usize,
    },
    Cancel,
    /// The trackpad moved the cursor this far.
    Motion(Vec2),
}

pub struct Touches {
    fingers: HashMap<i32, Pos2>,
    /// Between the fingers at the last scroll update.
    center: Pos2,
    /// The distance of the fingers when the second one landed, or at the last pinch update.
    spread: f32,
    pub mode: TouchMode,
    /// Where and when the first finger landed.
    down: Option<(Pos2, Instant)>,
    most_fingers: usize,
    pub slop: f32,
    long_press: Duration,
}

impl Touches {
    pub fn new(android_app: &AndroidApp) -> Self {
        let (slop, long_press) = touch_limits(android_app);
        Self {
            fingers: HashMap::new(),
            center: Pos2::ZERO,
            spread: 0.0,
            mode: TouchMode::Undecided,
            down: None,
            most_fingers: 0,
            slop,
            long_press,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.fingers.is_empty()
    }

    /// Forget the gesture. A button it holds must be released first.
    pub fn reset(&mut self) {
        self.fingers.clear();
        self.mode = TouchMode::Undecided;
        self.down = None;
        self.most_fingers = 0;
    }

    /// Where the finger is that will be a long press, and when, if it stays there.
    pub fn long_press_at(&self) -> Option<(Pos2, Instant)> {
        let waits = self.mode == TouchMode::Undecided && self.fingers.len() == 1;
        let (at, time) = self.down.filter(|_| waits)?;
        Some((at, time + self.long_press))
    }

    /// `None` while the gesture is undecided. Positions are in pixels.
    ///
    /// On the screen the pointer is where the finger is: a tap clicks, a long press is a right
    /// click, or a drag once it moves, and moving scrolls. As a trackpad one finger moves the
    /// cursor, taps click, two fingers scroll, three go sideways to the next virtual desktop, and
    /// moving after a long press drags. On both, a tap with two fingers is a right click, and they
    /// zoom when they move apart or together.
    pub fn resolve(
        &mut self,
        phase: TouchPhase,
        id: i32,
        at: Pos2,
        trackpad: bool,
    ) -> Option<Gesture> {
        match phase {
            TouchPhase::Start => {
                self.fingers.insert(id, at);
                self.most_fingers = self.most_fingers.max(self.fingers.len());
                self.center = self.centroid();
                self.spread = self.distance();
                if self.fingers.len() == 1 {
                    self.mode = TouchMode::Undecided;
                    self.down = Some((at, Instant::now()));
                    return Some(match trackpad {
                        // Something else may be under the pointer by now.
                        true => Gesture::Motion(Vec2::ZERO),
                        false => Gesture::Down(at),
                    });
                }
                if self.mode == TouchMode::LongPress {
                    // Could still be a two-finger tap, until the fingers move together.
                    self.mode = TouchMode::Undecided;
                }
                None
            }
            TouchPhase::Move => {
                let last = std::mem::replace(self.fingers.get_mut(&id)?, at);
                // Android tells of one after the other. Until the last, it looks like a pinch.
                if self.fingers.keys().any(|it| *it > id) {
                    return None;
                }
                let center = self.centroid();
                let past_slop = self.down.is_some_and(|(it, _)| it.distance(at) > self.slop);
                let gathers = !matches!(
                    self.mode,
                    TouchMode::Scroll | TouchMode::Pinch | TouchMode::Swipe
                );
                let by = center - self.center;
                // Scrolling starts after the slop, or it would begin with a jump.
                let start = self.center + by * (self.slop / by.length()).min(1.0);
                let sideways = trackpad && self.fingers.len() == 3 && by.x.abs() > by.y.abs();
                if sideways && gathers {
                    if by.x.abs() <= self.slop * 2.0 {
                        return None;
                    }
                    self.mode = TouchMode::Swipe;
                    return Some(Gesture::Swipe(-by.x.signum() as isize));
                }
                if self.fingers.len() > 1 && gathers {
                    if (self.distance() - self.spread).abs() > self.slop * 2.0 {
                        self.mode = TouchMode::Pinch;
                        self.spread = self.distance();
                    }
                    if self.mode == TouchMode::Pinch || self.center.distance(center) <= self.slop {
                        return None;
                    }
                    self.mode = TouchMode::Scroll;
                    self.center = start;
                } else if past_slop {
                    match self.mode {
                        TouchMode::Undecided if trackpad => self.mode = TouchMode::Move,
                        TouchMode::Undecided => {
                            self.mode = TouchMode::Scroll;
                            self.center = start;
                        }
                        TouchMode::LongPress => self.mode = TouchMode::Drag,
                        _ => {}
                    }
                }
                match self.mode {
                    TouchMode::Scroll => {
                        let by = center - std::mem::replace(&mut self.center, center);
                        let on_pad = trackpad;
                        (by != Vec2::ZERO).then_some(Gesture::Scroll { by, on_pad })
                    }
                    TouchMode::Pinch if self.fingers.len() == 2 => {
                        let spread = self.distance();
                        let by = spread / std::mem::replace(&mut self.spread, spread).max(1.0);
                        (by != 1.0).then_some(Gesture::Pinch(by))
                    }
                    TouchMode::Move | TouchMode::Drag if trackpad => {
                        Some(Gesture::Motion(at - last))
                    }
                    TouchMode::Drag => Some(Gesture::Drag(at)),
                    // Don't move the pointer yet, or a scroll would drag it along.
                    _ => None,
                }
            }
            TouchPhase::End | TouchPhase::Cancel => {
                // Unknown after a reset under a finger.
                self.fingers.remove(&id)?;
                if !self.fingers.is_empty() {
                    // The remaining fingers must not make the scroll jump.
                    self.center = self.centroid();
                    self.spread = self.distance();
                    return None;
                }
                let (mode, fingers) = (self.mode, self.most_fingers);
                self.reset();
                Some(match phase {
                    TouchPhase::Cancel => Gesture::Cancel,
                    _ => Gesture::Up { mode, at, fingers },
                })
            }
        }
    }

    /// Of two fingers.
    fn distance(&self) -> f32 {
        let mut fingers = self.fingers.values();
        match (fingers.next(), fingers.next()) {
            (Some(one), Some(other)) => one.distance(*other),
            _ => 0.0,
        }
    }

    fn centroid(&self) -> Pos2 {
        let sum = self
            .fingers
            .values()
            .fold(Vec2::ZERO, |sum, it| sum + it.to_vec2());
        (sum / self.fingers.len().max(1) as f32).to_pos2()
    }
}
