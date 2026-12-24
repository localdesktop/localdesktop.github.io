//! Moves the windows up when Android's keyboard would cover the text cursor. They keep their size:
//! an app takes far longer to draw at another one than the keyboard takes to come.

use egui::{emath::easing, pos2, vec2, Context, Id, Rect, Vec2};

use super::Shell;
use crate::android::desktop::{server::Server, windows::Content};

/// Of the keys that a terminal adds to Android's keyboard.
pub const EXTRA_KEYS_HEIGHT: f32 = 44.0;
/// Seconds to follow the text cursor to another place.
const ANIMATION: f32 = 0.14;
/// Around the text cursor.
const MARGIN: f32 = 6.0;
/// Under that of a Linux app once the keyboard is up. It may list suggestions there.
const ROOM: f32 = 100.0;
/// Of the line that was tapped.
const LINE: Vec2 = vec2(0.0, 40.0);

#[derive(Default)]
pub struct Pan {
    /// Where the text cursor was last, before the windows moved up.
    cursor: Option<Rect>,
    /// How far they move up.
    to: f32,
    /// How much was covered then.
    covered: f32,
    /// How far they were from there when the text cursor moved, and when that was.
    from: (f32, f64),
}

impl Shell {
    /// How many points of the screen's bottom can't be seen now.
    pub(super) fn covered(&self) -> f32 {
        let id = Id::unique("extra keys");
        let shown = self.keyboard > 0.0 && self.in_terminal();
        let part = self.ctx.animate_bool_with_time(id, shown, ANIMATION);
        // They come out from behind the keyboard.
        self.keyboard + (part * EXTRA_KEYS_HEIGHT).min(self.keyboard)
    }

    /// The windows follow the keyboard at once, and the text cursor smoothly.
    pub(super) fn pan(&mut self, ctx: &Context, server: &mut Server) {
        let now = ctx.input(|it| it.time);
        let last = self.pan.cursor.unwrap_or(Rect::ZERO);
        // What is tapped later must not move away.
        let rises = server.covered > self.pan.covered;
        let room = if rises { ROOM } else { 0.0 };
        let cursor = self.text_cursor(server, room).unwrap_or(last);
        let Pan { from, .. } = self.pan;
        // They go down with the keyboard, at its speed.
        let to = self.pan.to - (self.pan.covered - server.covered).max(0.0);
        let part = ((now - from.1) as f32 / ANIMATION).min(1.0);
        let mut rest = from.0 * (1.0 - easing::cubic_out(part));
        // Android's keyboard only covers the phone, which is the one screen then.
        let screen = &server.screens[0];
        let up = server.lift(screen, cursor, to);
        let jump = server.lift(screen, last, to) - up;
        if jump != 0.0 {
            rest += jump;
            self.pan.from = (rest, now);
        }
        (self.pan.cursor, self.pan.to) = (Some(cursor), up);
        self.pan.covered = server.covered;
        let pan = screen.snap(pos2(0.0, up + rest)).y;
        if pan != server.pan || rest != 0.0 {
            server.pan = pan;
            server.stale_layout = true;
        }
    }

    /// Where the text cursor is in the window with the keys, before that moved up, with `room`
    /// under that of a Linux app.
    fn text_cursor(&self, server: &Server, room: f32) -> Option<Rect> {
        // What is held must not move away.
        if self.is_open() || !server.seat.buttons.is_empty() {
            return None;
        }
        let down = vec2(0.0, server.pan);
        let ours = || Some(self.output.ime?.cursor_rect.expand(MARGIN).translate(down));
        let Some(window) = server.focused_window() else {
            // In the name of a file on the desktop.
            self.icons.as_ref()?;
            return ours();
        };
        let frame = window.rest_rect(server);
        let (mut cursor, room) = match &window.content {
            Content::App(_) => (ours()?, 0.0),
            Content::Client(_) => {
                let cursor = match server.seat.pressed {
                    Some(at) => Rect::from_center_size(frame.clamp(at), LINE),
                    None => server.text_field()?.area.translate(down),
                };
                (cursor, room)
            }
        };
        // Otherwise it was scrolled away.
        let is_there = frame.y_range().contains(cursor.center().y);
        cursor.max.y = (cursor.bottom() + room).min(frame.bottom());
        is_there.then_some(cursor)
    }
}
