//! `zwp_pointer_gestures_v1`: two fingers that zoom.

use wayland_protocols::wp::pointer_gestures::zv1::server::{
    zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1,
    zwp_pointer_gesture_swipe_v1::ZwpPointerGestureSwipeV1,
    zwp_pointer_gestures_v1::{self, ZwpPointerGesturesV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, Resource};

use super::{seat::of, Inert, Server};

#[derive(Default)]
pub struct Pinches {
    all: Vec<ZwpPointerGesturePinchV1>,
    /// Between the fingers, compared to when they started.
    scale: Option<f32>,
}

impl Server {
    /// Two fingers over the surface under the pointer moved apart or together by this factor since
    /// the last time.
    pub fn send_pinch(&mut self, by: f32) {
        let (serial, time) = (self.serial(), self.time());
        let Some((surface, _)) = &self.seat.hovered else {
            return;
        };
        let begins = self.pinches.scale.is_none();
        let scale = self.pinches.scale.unwrap_or(1.0) * by;
        for pinch in of(&self.pinches.all, surface) {
            if begins {
                pinch.begin(serial, time, surface, 2);
            }
            pinch.update(time, 0.0, 0.0, scale as f64, 0.0);
        }
        self.pinches.scale = Some(scale);
    }

    pub fn end_pinch(&mut self) {
        let (serial, time) = (self.serial(), self.time());
        if let (Some(_), Some((surface, _))) = (self.pinches.scale.take(), &self.seat.hovered) {
            of(&self.pinches.all, surface).for_each(|it| it.end(serial, time, 0));
        }
    }
}

impl Dispatch<ZwpPointerGesturesV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &ZwpPointerGesturesV1,
        request: zwp_pointer_gestures_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwp_pointer_gestures_v1::Request::GetPinchGesture { id, .. } => {
                let all = &mut server.pinches.all;
                all.retain(|it| it.is_alive());
                all.push(init.init(id, Inert(())));
            }
            zwp_pointer_gestures_v1::Request::GetSwipeGesture { id, .. } => {
                let _: ZwpPointerGestureSwipeV1 = init.init(id, Inert(()));
            }
            _ => {}
        }
    }
}
