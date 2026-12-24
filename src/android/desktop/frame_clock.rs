use std::{
    ffi::{c_long, c_void},
    ptr::null_mut,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use ndk_sys::{
    AChoreographer_getInstance, AChoreographer_postFrameCallback, ALooper_forThread, ALooper_wake,
};

static REFRESHED: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn on_frame(_frame_time_nanos: c_long, _data: *mut c_void) {
    REFRESHED.store(true, Ordering::Relaxed);
    // Android doesn't return to our loop for a callback alone.
    ALooper_wake(ALooper_forThread());
}

/// Paces the compositor to the display: one tick per requested refresh, so it draws and releases
/// frame callbacks at most once per frame and sleeps when nothing changes.
#[derive(Default)]
pub struct FrameClock {
    requested_at: Option<Instant>,
    /// When to tick without the phone's screen.
    deadline: Option<Instant>,
    ticked_at: Option<Instant>,
}

/// A callback that hasn't fired by then was lost (e.g. the window went away), so post another.
const LOST_CALLBACK_AFTER: Duration = Duration::from_millis(250);

impl FrameClock {
    /// Ask for a tick at the phone's next refresh. Call it on the main thread, whose looper
    /// delivers it.
    pub fn request(&mut self) {
        let now = Instant::now();
        let waiting = |at| now.duration_since(at) < LOST_CALLBACK_AFTER;
        if !self.requested_at.is_some_and(waiting) {
            self.requested_at = Some(now);
            unsafe {
                AChoreographer_postFrameCallback(
                    AChoreographer_getInstance(),
                    Some(on_frame),
                    null_mut(),
                )
            };
        }
    }

    /// Ask for a tick `period` after the last one instead: Android may stop the refreshes of an app
    /// that is in the background.
    pub fn request_after(&mut self, period: Duration) {
        let next = self.ticked_at.map(|it| it + period);
        let now = Instant::now();
        self.deadline.get_or_insert(next.unwrap_or(now).max(now));
    }

    /// Whether the display refreshed since the last call.
    pub fn tick(&mut self) -> bool {
        let timer = self.deadline.is_some_and(|at| at <= Instant::now());
        let tick = REFRESHED.swap(false, Ordering::Relaxed) || timer;
        if tick {
            *self = Self {
                ticked_at: Some(Instant::now()),
                ..Self::default()
            };
        }
        tick
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }
}
