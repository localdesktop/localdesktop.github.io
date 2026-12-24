//! The clock and the state of the device in the bar, and the menu behind them.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use egui::{
    pos2, vec2, Align2, Color32, Frame, Popup, PopupCloseBehavior, Pos2, Rect, RectAlign, Response,
    ScrollArea, Sense, Ui,
};

use super::{icons, notices::Notices, theme, widgets, Action, Shared};
use crate::android::{
    desktop::{
        apps::{files::words::Date, OurApp},
        system::{self, Network},
    },
    external_display, wireless_display,
};

const WIDTH: f32 = 340.0;
/// Between the symbols in the bar.
const STEP: f32 = 28.0;
const CHARGING: Color32 = Color32::from_rgb(0x4c, 0xc2, 0x7a);
const LOW: Color32 = Color32::from_rgb(0xe5, 0x53, 0x4b);

/// Its part of the bar, and the menu below it.
pub fn button(ui: &mut Ui, shared: &mut Shared, notices: &mut Notices) {
    system::refresh();
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let next_minute = 60_000 - now.unwrap_or_default().as_millis() as u64 % 60_000;
    ui.ctx()
        .request_repaint_after(Duration::from_millis(next_minute));

    let Some(state) = system::state() else {
        return;
    };
    let unseen = notices.unseen();
    let color = theme::LIGHT;
    let time = ui
        .painter()
        .layout_no_wrap(Date::now().time(), theme::font(), color);
    let symbols = 2 + i32::from(state.battery.is_some()) + i32::from(unseen > 0);
    let size = vec2(
        symbols as f32 * STEP + time.size().x + 32.0,
        ui.available_height(),
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());

    let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&response));
    let below = rect.with_max_x(rect.right() - 4.0);
    let ground = below.shrink2(vec2(0.0, 4.0));
    widgets::ground(ui, &response, ground, color, open);
    let mut at = pos2(rect.left() + 24.0, rect.center().y);
    if unseen > 0 {
        icons::paint(ui, "bell", at, 18.0, color);
        at.x += STEP;
    }
    icons::paint(ui, network(state.network).0, at, 18.0, color);
    at.x += STEP;
    let volume = if state.volume == 0 { "muted" } else { "volume" };
    icons::paint(ui, volume, at, 18.0, color);
    at.x += STEP;
    if let Some(percent) = state.battery {
        battery(ui, at, percent, state.charging, color);
        at.x += STEP;
    }
    let right = pos2(rect.right() - 14.0, at.y);
    let at = right - vec2(time.size().x, time.size().y / 2.0);
    ui.painter().galley(at, time, color);

    let screen = ui.ctx().content_rect();
    let around = 46.0;
    Popup::from_toggle_button_response(&response)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .anchor(below)
        .align(RectAlign::BOTTOM_END)
        .align_alternatives(&[])
        .gap(2.0)
        .frame(Frame::window(ui.style()).inner_margin(14))
        .show(|ui| {
            ui.set_width(WIDTH.min(screen.width() - around));
            let room = screen.bottom() - rect.bottom() - around;
            let mut area = ScrollArea::vertical()
                .min_scrolled_height(room)
                .max_height(room);
            // It opens at the top.
            if ui.is_sizing_pass() {
                area = area.vertical_scroll_offset(0.0);
            }
            area.show(ui, |ui| {
                panel(ui, shared);
                notices.list(ui, shared);
            });
        });
}

fn panel(ui: &mut Ui, shared: &mut Shared) {
    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
    let Some(state) = system::state() else {
        return;
    };
    ui.heading(state.date);
    ui.add_space(2.0);

    ui.columns_const(|[left, right]| {
        if tile(left, "moon", "Dark mode", shared.settings.is_dark()).clicked() {
            shared.settings.toggle_dark();
        }
        if tile(right, "keyboard", "Keyboard", false).clicked() {
            external_display::show_keyboard(&shared.android_app);
            right.close();
        }
        let on = wireless_display::is_running();
        if tile(left, "display", "Wireless display", on).clicked() {
            wireless_display::open(&shared.android_app);
            left.close();
        }
        if tile(right, "settings", "Settings", false).clicked() {
            shared.actions.push(Action::Open(OurApp::Settings));
            right.close();
        }
    });
    widgets::volume(ui);

    ui.horizontal(|ui| {
        let muted = theme::palette(ui.visuals()).muted;
        let (symbol, name) = network(state.network);
        let (rect, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
        icons::paint(ui, symbol, rect.center(), 18.0, muted);
        ui.colored_label(muted, name);
        if let Some(percent) = state.battery {
            ui.add_space(8.0);
            let (rect, _) = ui.allocate_exact_size(vec2(20.0, 32.0), Sense::hover());
            battery(ui, rect.center(), percent, state.charging, muted);
            let charging = state.charging && percent < 100;
            let charging = if charging { ", charging" } else { "" };
            ui.colored_label(muted, format!("{percent}%{charging}"));
        }
    });
}

/// A large button that can be on.
fn tile(ui: &mut Ui, symbol: &str, text: &str, on: bool) -> Response {
    let size = vec2(ui.available_width(), 44.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let palette = theme::palette(ui.visuals());
    let lit = ui.ctx().animate_bool(response.id, response.hovered());
    let part = ui.ctx().animate_bool(response.id.with("on"), on);
    let fill = palette.soft.lerp_to_gamma(palette.line, lit);
    let fill = fill.lerp_to_gamma(palette.chosen, part);
    let color = palette.text.lerp_to_gamma(palette.on_chosen, part);
    ui.painter().rect_filled(rect, theme::SMALL_CORNER, fill);
    icons::paint(
        ui,
        symbol,
        rect.left_center() + vec2(16.0, 0.0),
        18.0,
        color,
    );
    let room = rect
        .with_min_x(rect.left() + 34.0)
        .with_max_x(rect.right() - 6.0);
    widgets::text(ui, room, Align2::LEFT_CENTER, text, theme::font(), color);
    response
}

/// Its symbol and its name.
fn network(network: Network) -> (&'static str, &'static str) {
    match network {
        Network::Offline => ("offline", "Offline"),
        Network::Wifi => ("wifi", "Wi-Fi"),
        Network::Mobile => ("mobile", "Mobile data"),
        Network::Cable => ("cable", "Ethernet"),
    }
}

fn battery(ui: &Ui, center: Pos2, percent: i32, charging: bool, color: Color32) {
    icons::paint(ui, "battery", center, 20.0, color);
    let fill = match percent {
        _ if charging => CHARGING,
        ..=15 => LOW,
        _ => color,
    };
    // Inside of the symbol's lines.
    let room = Rect::from_min_size(center - vec2(6.0, 2.5), vec2(9.5, 5.0));
    let width = room.width() * percent.clamp(15, 100) as f32 / 100.0;
    let level = room.with_max_x(room.left() + width);
    ui.painter().rect_filled(level, 0.5, fill);
}
