//! Buttons and such, the same in every part of the desktop.

use std::sync::Arc;

use egui::{
    containers::menu::SubMenu,
    lerp, pos2,
    style::HandleShape,
    text::{LayoutJob, TextWrapping},
    vec2, Align, Align2, Area, Button, Color32, Context, FontId, Frame, Galley, Id, LayerId,
    Layout, Margin, Order, Popup, PopupCloseBehavior, Pos2, Rect, RectAlign, Response, RichText,
    Sense, Slider, Stroke, TextEdit, Ui, Widget,
};

use super::{icons, theme, Shared};
use crate::android::desktop::{pictures, system, windows::Window};

/// The one thing most people came to do.
pub fn primary_button(ui: &mut Ui, text: &str) -> Response {
    let theme::Palette {
        chosen, on_chosen, ..
    } = theme::palette(ui.visuals());
    let text = RichText::new(text)
        .font(theme::bold_font())
        .color(on_chosen);
    let stroke = Stroke::new(1.0, chosen);
    Button::new(text).fill(chosen).stroke(stroke).ui(ui)
}

/// Behind something to press, stronger if it is chosen or below the pointer.
pub fn ground(ui: &Ui, response: &Response, rect: Rect, color: Color32, chosen: bool) {
    let hovered = ui.ctx().animate_bool(response.id, response.hovered());
    let chosen = ui.ctx().animate_bool(response.id.with("chosen"), chosen);
    let pressed = if response.is_pointer_button_down_on() {
        0.06
    } else {
        0.0
    };
    let strength = 0.18 * chosen + 0.09 * hovered * (1.0 - chosen) + pressed;
    let fill = color.gamma_multiply(strength);
    // Tiles are rounder than rows and buttons.
    let corner = match rect.height() {
        ..40.0 => theme::SMALL_CORNER.min((rect.height() / 5.0) as u8),
        _ => 12,
    };
    ui.painter().rect_filled(rect, corner, fill);
}

/// A symbol to click, as large as a finger needs. `hint` says what it does.
pub fn icon_button(ui: &mut Ui, symbol: &str, hint: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    let mut color = ui.visuals().text_color();
    if !ui.is_enabled() {
        color = color.gamma_multiply(0.4);
    }
    ground(ui, &response, rect, color, false);
    icons::paint(ui, symbol, rect.center(), 18.0, color);
    response.on_hover_text(hint)
}

/// What belongs together, each with a symbol and a hint, or `""` and a text. One can be chosen,
/// and some can be off.
pub fn segments(ui: &mut Ui, all: &[(&str, &str, bool)], chosen: Option<usize>) -> Option<usize> {
    let width = if all[0].0.is_empty() { 80.0 } else { 38.0 };
    let size = vec2(width * all.len() as f32, 32.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let color = theme::palette(ui.visuals()).text;
    let ground = rect.shrink2(vec2(0.0, 2.0));
    let fill = color.gamma_multiply(0.06);
    ui.painter().rect_filled(ground, theme::SMALL_CORNER, fill);
    let mut clicked = None;
    for (index, (symbol, name, enabled)) in all.iter().enumerate() {
        let left = rect.left() + width * index as f32;
        let part = Rect::from_min_size(pos2(left, rect.top()), vec2(width, 32.0));
        let (sense, color) = match enabled {
            true => (Sense::click(), color),
            false => (Sense::hover(), color.gamma_multiply(0.4)),
        };
        let mut response = ui.interact(part, ui.scope_id().with(name), sense);
        self::ground(
            ui,
            &response,
            part.shrink2(vec2(2.0, 4.0)),
            color.gamma_multiply(0.8),
            chosen == Some(index),
        );
        if symbol.is_empty() {
            let align = Align2::CENTER_CENTER;
            ui.painter()
                .text(part.center(), align, name, theme::font(), color);
        } else {
            icons::paint(ui, symbol, part.center(), 18.0, color);
            response = response.on_hover_text(*name);
        }
        if response.clicked() {
            clicked = Some(index);
        }
    }
    clicked
}

pub fn field(ui: &mut Ui, text: &mut String, hint: &str, secret: bool) -> Response {
    let field = TextEdit::singleline(text)
        .hint_text(hint)
        .password(secret)
        .background_color(theme::palette(ui.visuals()).paper)
        .margin(Margin::symmetric(8, 6))
        .desired_width(200.0);
    ui.add(field)
}

/// A field to type what to look for, as wide as it says.
pub fn search_field(ui: &mut Ui, id: Id, words: &mut String, width: f32) -> Response {
    let field = TextEdit::singleline(words)
        .id(id)
        .hint_text("Search")
        .align(Align2::LEFT_CENTER)
        .margin(Margin {
            left: 30,
            ..Margin::same(6)
        });
    let field = ui.add_sized(vec2(width, 28.0), field.cursor_at_end(true));
    let at = field.rect.left_center() + vec2(16.0, 0.0);
    let color = theme::palette(ui.visuals()).muted;
    icons::paint(ui, "search", at, 16.0, color);
    field
}

/// Above lines of a sidebar that belong together.
pub fn section(ui: &mut Ui, text: &str) {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 26.0));
    let (color, font) = (
        theme::palette(ui.visuals()).muted,
        theme::bold(theme::SMALL_TEXT),
    );
    let room = rect.with_min_x(rect.left() + 8.0);
    self::text(ui, room, Align2::LEFT_CENTER, text, font, color);
}

/// A line of a sidebar.
pub fn sidebar_item(ui: &mut Ui, symbol: &str, text: &str, selected: bool) -> Response {
    sidebar_offer(ui, symbol, text, selected, "")
}

/// The same for something that isn't there until a click does what `offer` says, unless that is
/// empty.
pub fn sidebar_offer(
    ui: &mut Ui,
    symbol: &str,
    text: &str,
    selected: bool,
    offer: &str,
) -> Response {
    let size = vec2(ui.available_width(), 32.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let palette = theme::palette(ui.visuals());
    let color = palette.text;
    ground(ui, &response, rect, color.gamma_multiply(0.55), selected);
    let (symbol_color, color) = match offer {
        "" => (palette.link, color),
        _ => (palette.muted, palette.muted),
    };
    let at = rect.left_center() + vec2(16.0, 0.0);
    icons::paint(ui, symbol, at, 18.0, symbol_color);
    let mut room = rect.with_min_x(rect.left() + 32.0);
    if !offer.is_empty() {
        room.max.x -= 8.0;
        let font = theme::small_font();
        room.max.x -= self::text(ui, room, Align2::RIGHT_CENTER, offer, font, palette.link) + 8.0;
    }
    self::text(ui, room, Align2::LEFT_CENTER, text, theme::font(), color);
    response
}

/// How high a row of tabs is.
pub const TABS: f32 = 36.0;

/// What was clicked in a row of tabs.
pub enum TabWish {
    Show(usize),
    Close(usize),
    New,
}

/// A row of tabs, and a button for a new one. `also` can add something to each.
pub fn tabs(
    ui: &Ui,
    strip: Rect,
    titles: &[String],
    active: usize,
    color: Color32,
    mut also: impl FnMut(&Ui, usize, Rect),
) -> Option<TabWish> {
    let strip = strip.shrink2(vec2(6.0, 0.0));
    let plus = strip.with_min_x(strip.right() - TABS);
    let width = (plus.left() - strip.left()) / titles.len() as f32;
    let mut wish = None;
    for (index, title) in titles.iter().enumerate() {
        let left = strip.left() + index as f32 * width;
        let tab = Rect::from_min_size(pos2(left, strip.top()), vec2(width, TABS));
        let id = ui.scope_id().with(("tab", index));
        let response = ui.interact(tab, id, Sense::click());
        let active = index == active;
        let shape = tab.shrink2(vec2(2.0, 3.0));
        ground(ui, &response, shape, color, active);
        let color = color.gamma_multiply(if active { 0.9 } else { 0.55 });
        let cross = tab.with_max_x(tab.left() + TABS.min(width));
        // On a narrow one it would leave no place to choose the tab.
        let has_cross = active || width > 3.0 * TABS;
        let margin = if has_cross { TABS } else { 8.0 };
        let room = tab.shrink2(vec2(margin, 0.0));
        let (align, font) = (Align2::CENTER_CENTER, theme::small_font());
        text(ui, room, align, title, font, color);
        let mut closes = response.middle_clicked();
        if has_cross {
            let close = ui.interact(cross, id.with("close"), Sense::click());
            icons::paint(ui, "close", cross.center(), 12.0, color);
            closes |= close.clicked() || close.middle_clicked();
        }
        if closes {
            wish = Some(TabWish::Close(index));
        } else if response.clicked() {
            wish = Some(TabWish::Show(index));
        }
        also(ui, index, shape);
    }
    let new = ui.interact(plus, ui.scope_id().with("new tab"), Sense::click());
    ground(ui, &new, plus.shrink(3.0), color, false);
    icons::paint(ui, "plus", plus.center(), 15.0, color);
    if new.clicked() {
        wish = Some(TabWish::New);
    }
    wish
}

/// A line of a menu.
pub fn menu_item(ui: &mut Ui, text: &str) -> bool {
    menu_line(ui, None, text, "")
}

/// Without a `symbol` there is no space for one either. `keys` do the same.
pub fn menu_line(ui: &mut Ui, symbol: Option<&str>, text: &str, keys: &str) -> bool {
    let clicked = menu_row(ui, symbol, text, keys, false).clicked();
    if clicked {
        // After a finger there is no pointer, and egui would leave a submenu open.
        ui.close();
    }
    clicked
}

/// Between lines of a menu that belong together.
pub fn menu_gap(ui: &mut Ui) {
    // The others say how wide the menu is.
    let width = if ui.is_sizing_pass() {
        0.0
    } else {
        ui.available_width()
    };
    let (_, rect) = ui.allocate_space(vec2(width, 7.0));
    let line = ui.visuals().window_stroke;
    let across = rect.shrink2(vec2(10.0, 0.0)).x_range();
    ui.painter().hline(across, rect.center().y, line);
}

/// A line that opens another menu.
pub fn submenu(ui: &mut Ui, symbol: Option<&str>, text: &str, content: impl FnOnce(&mut Ui)) {
    let row = menu_row(ui, symbol, text, "", true);
    SubMenu::new().show(ui, &row, content);
}

fn menu_row(ui: &mut Ui, symbol: Option<&str>, text: &str, keys: &str, opens: bool) -> Response {
    let palette = theme::palette(ui.visuals());
    let color = Color32::PLACEHOLDER;
    let text = line(ui, text.into(), theme::font(), color, 360.0);
    let keys = line(ui, keys.into(), theme::small_font(), color, 160.0);
    let left = match symbol {
        Some(_) => theme::SYMBOL_INDENT,
        None => ui.spacing().indent,
    };
    let right = if opens || keys.size().x > 0.0 {
        keys.size().x + 34.0
    } else {
        10.0
    };
    let width = (left + text.size().x + right).max(160.0);
    let (rect, response) = ui.allocate_at_least(vec2(width, 30.0), Sense::click());
    let lit = response.hovered() || response.has_focus();
    let (color, muted) = match (ui.is_enabled(), lit) {
        (false, _) => (palette.muted.gamma_multiply(0.7), palette.muted),
        (_, true) => (palette.on_chosen, palette.on_chosen),
        _ => (palette.text, palette.muted),
    };
    if lit {
        ui.painter()
            .rect_filled(rect, theme::SMALL_CORNER, palette.chosen);
    }
    let middle = rect.center().y;
    if let Some(symbol) = symbol.filter(|it| !it.is_empty()) {
        icons::paint(ui, symbol, pos2(rect.left() + 18.0, middle), 16.0, color);
    }
    if opens {
        let at = pos2(rect.right() - 12.0, middle);
        icons::paint(ui, "forward", at, 13.0, muted);
    }
    let at = pos2(rect.left() + left, middle - text.size().y / 2.0);
    ui.painter().galley(at, text, color);
    let at = pos2(rect.right() - 10.0, middle) - vec2(keys.size().x, keys.size().y / 2.0);
    ui.painter().galley(at, keys, muted);
    response
}

/// The empty part of a switch or slider.
fn off(palette: &theme::Palette) -> Color32 {
    palette.line.lerp_to_gamma(palette.muted, 0.25)
}

/// On or off.
pub fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(36.0, 32.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let part = ui.ctx().animate_bool(response.id, *on);
    let palette = theme::palette(ui.visuals());
    let fill = off(&palette).lerp_to_gamma(palette.accent, part);
    let radius = 10.0;
    ui.painter()
        .rect_filled(rect.shrink2(vec2(0.0, 6.0)), radius, fill);
    let x = lerp(rect.left() + radius..=rect.right() - radius, part);
    ui.painter()
        .circle_filled(pos2(x, rect.center().y), radius - 2.0, theme::LIGHT);
    response
}

/// Choose one of the steps from 0 to `max`, as wide as there is room.
pub fn slider(ui: &mut Ui, value: &mut i32, max: i32) -> Response {
    ui.scope(|ui| {
        let palette = theme::palette(ui.visuals());
        ui.spacing_mut().slider_width = ui.available_width();
        ui.spacing_mut().slider_rail_height = 4.0;
        ui.spacing_mut().interact_size.y = 25.0;
        ui.visuals_mut().selection.bg_fill = palette.accent;
        ui.visuals_mut().widgets.inactive.bg_fill = off(&palette);
        let widgets = &mut ui.visuals_mut().widgets;
        for state in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ] {
            state.fg_stroke = Stroke::NONE;
        }
        let slider = Slider::new(value, 0..=max).handle_shape(HandleShape::Circle);
        let response = ui.add(slider.show_value(false));
        // Over the handle and its outline, which can't have colors of their own.
        let radius = response.rect.height() / 2.5;
        let track = response.rect.shrink(radius);
        let part = *value as f32 / max as f32;
        let center = pos2(lerp(track.left()..=track.right(), part), track.center().y);
        let edge = Stroke::new(1.0, off(&palette));
        ui.painter()
            .circle(center, radius + 1.0, theme::LIGHT, edge);
        response
    })
    .inner
}

/// The volume of Android, which Linux follows.
pub fn volume(ui: &mut Ui) {
    let Some(system::State {
        mut volume,
        max_volume,
        ..
    }) = system::state()
    else {
        return;
    };
    ui.spacing_mut().interact_size.y = 32.0;
    ui.horizontal(|ui| {
        let (symbol, hint) = match volume {
            0 => ("muted", "Turn the sound on"),
            _ => ("volume", "Mute"),
        };
        if icon_button(ui, symbol, hint).clicked() {
            system::mute();
        }
        if slider(ui, &mut volume, max_volume).changed() {
            system::set_volume(volume);
        }
    });
}

/// What the user has to look at first, in the middle of what is in sight of a screen, as long as
/// the popup with this id is open. `add` gets how much height there is.
pub fn dialog(ctx: &Context, id: Id, sight: Rect, width: f32, add: impl FnOnce(&mut Ui, f32)) {
    let room = sight.size() - vec2(64.0, 120.0);
    let middle = RectAlign {
        parent: Align2::CENTER_CENTER,
        child: Align2::CENTER_CENTER,
    };
    Popup::new(id, ctx.clone(), sight, LayerId::background())
        .open_memory(None)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .align(middle)
        .frame(Frame::window(&ctx.global_style()).inner_margin(18))
        .show(|ui| {
            ui.set_width(width.min(room.x));
            add(ui, room.y);
        });
}

/// Rows that belong together.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let fill = theme::palette(ui.visuals()).soft;
    let frame = Frame::new()
        .fill(fill)
        .corner_radius(theme::CORNER)
        .inner_margin(Margin::symmetric(12, 0));
    frame
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            add(ui)
        })
        .inner
}

/// A line of a card: what it is at the left, its value or a control at the right.
pub fn row<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let top = ui.cursor().top();
    if top > ui.max_rect().top() {
        let line = ui.visuals().window_stroke;
        ui.painter().hline(ui.max_rect().x_range(), top, line);
    }
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 44.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_height(44.0);
            ui.label(title);
            ui.with_layout(Layout::right_to_left(Align::Center), add)
                .inner
        },
    )
    .inner
}

/// One line of text, cut off where there is no more room.
pub fn line(ui: &Ui, text: String, font: FontId, color: Color32, room: f32) -> Arc<Galley> {
    let mut line = LayoutJob::simple_singleline(text, font, color);
    line.wrap = TextWrapping::truncate_at_width(room.max(0.0));
    ui.painter().layout_job(line)
}

/// The same, painted at its place in a rectangle. Returns how wide it is.
pub fn text(
    ui: &Ui,
    rect: Rect,
    align: Align2,
    text: impl Into<String>,
    font: FontId,
    color: Color32,
) -> f32 {
    let text = line(ui, text.into(), font, color, rect.width());
    let size = text.size();
    let at = align.align_size_within_rect(size, rect).min;
    ui.painter().galley(at, text, color);
    size.x
}

/// The name below a picture, in up to two lines, which are on `ground`.
pub fn caption(ui: &Ui, text: String, color: Color32, ground: Color32, at: Pos2, width: f32) {
    let mut name = LayoutJob::simple(text, theme::small_font(), color, width);
    name.halign = Align::Center;
    name.wrap.max_rows = 2;
    let name = ui.painter().layout_job(name);
    for row in &name.rows {
        let rect = row.rect().translate(at.to_vec2()).expand2(vec2(6.0, 1.0));
        ui.painter().rect_filled(rect, 5.0, ground);
    }
    ui.painter().galley(at, name, color);
}

/// Above the windows, for something that takes a while. It is around `center`, but inside `room`.
pub fn floating_card<R>(
    ctx: &Context,
    id: Id,
    room: Rect,
    center: Pos2,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let area = Area::new(id).order(Order::Foreground);
    let area = area.pivot(Align2::CENTER_CENTER).constrain_to(room);
    let shown = area.fixed_pos(center).show(ctx, |ui| {
        let frame = Frame::popup(ui.style()).inner_margin(12);
        let layout = Layout::left_to_right(Align::Center);
        frame.show(ui, |ui| {
            ui.allocate_ui_with_layout(vec2(320.0, 32.0), layout, add)
                .inner
        })
    });
    shown.inner.inner
}

/// The picture of the app a window belongs to.
pub fn window_icon(ui: &Ui, shared: &Shared, window: &Window, rect: Rect) {
    let entry = shared.entries.of_window(&window.app_id);
    let (picture, name) = match entry {
        Some(entry) => (&entry.icon, entry.name.clone()),
        None => (&window.app_id, window.title()),
    };
    pictures::paint(ui.painter(), &[picture], &name, rect);
}

/// Fingers scroll, and mice drag. Before a finger is down there is no pointer.
pub fn is_mouse(ctx: &Context) -> bool {
    let touch = |it: &egui::Event| matches!(it, egui::Event::Touch { .. });
    ctx.input(|it| {
        it.pointer.latest_pos().is_some() && !it.any_touches() && !it.events.iter().any(touch)
    })
}
