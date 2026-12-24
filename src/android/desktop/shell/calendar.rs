//! The clock in the bar, and the month behind it.

use std::{
    mem::zeroed,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use egui::{
    vec2, Align, Align2, Event, Frame, Id, Key, Layout, Modifiers, MouseWheelUnit, Popup,
    PopupCloseBehavior, Pos2, Rect, RectAlign, Sense, Ui, Vec2,
};

use super::{bar, theme, widgets};
use crate::android::desktop::{
    apps::files::words::{Date, MONTHS},
    system,
};

const DAYS: [&str; 7] = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];
const CELL: Vec2 = vec2(42.0, 36.0);
/// How far to swipe or to scroll for the next month.
const STEP: f32 = 48.0;

/// Which month is shown.
#[derive(Clone, Copy, Default)]
struct Shown {
    /// How many after this one.
    ahead: i32,
    /// Scrolled, but not far enough yet.
    scrolled: f32,
    /// Where it was pressed.
    from: Option<Pos2>,
}

pub fn button(ui: &mut Ui) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let next_minute = 60_000 - now.unwrap_or_default().as_millis() as u64 % 60_000;
    ui.ctx()
        .request_repaint_after(Duration::from_millis(next_minute));
    let time = Date::now().time();
    let time = ui
        .painter()
        .layout_no_wrap(time, theme::font(), theme::LIGHT);
    let response = bar::button(ui, "clock", time.size().x + 22.0);
    let at = response.rect.center() - time.size() / 2.0;
    ui.painter().galley(at, time, theme::LIGHT);
    Popup::from_toggle_button_response(&response)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .align(RectAlign::BOTTOM_END)
        .gap(2.0)
        .frame(Frame::window(ui.style()).inner_margin(14))
        .show(month);
}

/// This day at noon, also if the month doesn't have so many.
fn day(year: i32, month: i32, day: i32) -> libc::tm {
    unsafe {
        let mut date: libc::tm = zeroed();
        (date.tm_year, date.tm_mon, date.tm_mday) = (year, month, day);
        (date.tm_hour, date.tm_isdst) = (12, -1);
        libc::mktime(&mut date);
        date
    }
}

fn month(ui: &mut Ui) {
    let id = Id::unique("calendar");
    let mut shown: Shown = match ui.is_sizing_pass() {
        true => Shown::default(),
        false => ui.data(|it| it.get_temp(id)).unwrap_or_default(),
    };
    let today = Date::now().0;
    let first = day(today.tm_year, today.tm_mon + shown.ahead, 1);
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    ui.set_width(7.0 * CELL.x);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        let name = MONTHS[first.tm_mon as usize % 12];
        ui.heading(format!("{name} {}", first.tm_year + 1900));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::icon_button(ui, "forward", "Next month").clicked() {
                shown.ahead += 1;
            }
            if widgets::icon_button(ui, "back", "Previous month").clicked() {
                shown.ahead -= 1;
            }
        });
    });
    ui.add_space(8.0);

    let start = system::state().map_or(1, |it| it.first_weekday);
    let before = (first.tm_wday - start).rem_euclid(7);
    // Always as many rows, so that the arrows stay where they are.
    let (grid, response) = ui.allocate_exact_size(CELL * vec2(7.0, 7.0), Sense::drag());
    let palette = theme::palette(ui.visuals());
    let center = Align2::CENTER_CENTER;
    for column in 0..7 {
        let place = grid.min + vec2(column as f32 * CELL.x, 0.0);
        let name = DAYS[(start + column) as usize % 7];
        let rect = Rect::from_min_size(place, CELL);
        let font = theme::small_font();
        widgets::text(ui, rect, center, name, font, palette.muted);
        for row in 0..6 {
            let rect = rect.translate(vec2(0.0, (row + 1) as f32 * CELL.y));
            let number = row * 7 + column - before + 1;
            let date = day(first.tm_year, first.tm_mon, number);
            let is_today = (date.tm_year, date.tm_yday) == (today.tm_year, today.tm_yday);
            let color = match date.tm_mon == first.tm_mon {
                _ if is_today => palette.on_chosen,
                true => palette.text,
                false => palette.muted.gamma_multiply(0.5),
            };
            if is_today {
                let radius = CELL.min_elem() / 2.0 - 1.0;
                ui.painter()
                    .circle_filled(rect.center(), radius, palette.chosen);
            }
            let number = date.tm_mday.to_string();
            widgets::text(ui, rect, center, number, theme::font(), color);
        }
    }

    let pressed = |key| ui.input_mut(|it| it.consume_key(Modifiers::NONE, key));
    shown.ahead += i32::from(pressed(Key::ArrowRight)) - i32::from(pressed(Key::ArrowLeft));
    if response.dragged() {
        shown.from = shown.from.or(response.interact_pointer_pos());
    } else if let (Some(from), Some(to)) = (shown.from.take(), response.interact_pointer_pos()) {
        shown.ahead -= ((to.x - from.x) / STEP).clamp(-1.0, 1.0) as i32;
    }
    if ui.rect_contains_pointer(ui.min_rect()) {
        let events = ui.input(|it| it.events.clone());
        for event in events {
            if let Event::MouseWheel { unit, delta, .. } = event {
                let step = if unit == MouseWheelUnit::Line {
                    STEP
                } else {
                    1.0
                };
                shown.scrolled -= (delta.x + delta.y) * step;
            }
        }
        let steps = (shown.scrolled / STEP).trunc();
        shown.scrolled -= steps * STEP;
        shown.ahead += steps as i32;
    }
    ui.data_mut(|it| it.insert_temp(id, shown));
}
