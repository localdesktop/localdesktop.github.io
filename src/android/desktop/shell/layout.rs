//! The sidebar and the toolbar that our apps share. They take the place of a title bar.

use egui::{
    vec2, Align, Align2, Color32, CornerRadius, Frame, Layout, Rect, Response, Sense, Stroke, Ui,
    UiBuilder, Vec2,
};

use super::{theme, widgets::icon_button};

pub const TOOLBAR: f32 = 52.0;
const SIDEBAR: f32 = 208.0;
/// Narrower windows have no room for a sidebar, as on phones.
const NARROW: f32 = 560.0;

/// What an app has to know about its window.
#[derive(Clone, Copy)]
pub struct Chrome {
    /// It gets the keys.
    pub focused: bool,
    /// `Shared::drag` is over it.
    pub dragged: bool,
    pub corner: u8,
    /// How far the buttons of the window reach into it. They are on one side only.
    pub left: f32,
    pub right: f32,
}

impl Chrome {
    pub fn is_narrow(ui: &Ui) -> bool {
        ui.max_rect().width() < NARROW
    }

    /// What the sidebar and the toolbar leave.
    pub fn content(ui: &Ui) -> Rect {
        let side = if Self::is_narrow(ui) { 0.0 } else { SIDEBAR };
        let all = ui.max_rect();
        Rect::from_min_max(all.min + vec2(side, TOOLBAR), all.max)
    }

    /// The row at the top. Its empty parts move the window. A line tells that the content below
    /// is `scrolled`, and a button opens the sidebar where that is hidden.
    pub fn toolbar(&self, ui: &mut Ui, scrolled: bool, sidebar: &mut bool) -> Ui {
        let content = Self::content(ui);
        let top = ui.max_rect().top();
        let mut row = Rect::from_x_y_ranges(content.x_range(), top..=content.top());
        if scrolled {
            let line = Stroke::new(1.0, theme::palette(ui.visuals()).line);
            ui.painter().hline(row.x_range(), row.bottom() - 0.5, line);
        }
        let narrow = Self::is_narrow(ui);
        row.min.x += if narrow { self.left + 8.0 } else { 8.0 };
        row.max.x -= self.right + 12.0;
        let layout = Layout::left_to_right(Align::Center);
        let builder = UiBuilder::new().id_salt("toolbar").max_rect(row);
        let mut ui = ui.new_child(builder.layout(layout));
        ui.spacing_mut().item_spacing.x = 4.0;
        if narrow && icon_button(&mut ui, "sidebar", "Sidebar").clicked() {
            *sidebar = true;
        }
        ui
    }

    /// The left side of the window, below its buttons if they are there. Where it is hidden it comes over everything
    /// else while it is `open`, so it has to be the last one.
    pub fn sidebar(&self, ui: &mut Ui, open: &mut bool) -> Option<Ui> {
        let all = ui.max_rect();
        let side = all.with_max_x(all.left() + SIDEBAR);
        if !Self::is_narrow(ui) {
            *open = false;
        } else if *open {
            *open = !self.cover(ui).clicked();
            ui.interact(side, ui.scope_id().with("sidebar"), Sense::click());
        } else {
            return None;
        }
        let corners = CornerRadius {
            nw: self.corner,
            sw: self.corner,
            ..CornerRadius::ZERO
        };
        let fill = theme::palette(ui.visuals()).side;
        ui.painter().rect_filled(side, corners, fill);
        let above = if self.left > 0.0 { TOOLBAR } else { 12.0 };
        let room = side.with_min_y(side.top() + above);
        let builder = UiBuilder::new().id_salt("side");
        let mut ui = ui.new_child(builder.max_rect(room.shrink2(vec2(10.0, 0.0))));
        ui.spacing_mut().item_spacing.y = 0.0;
        Some(ui)
    }

    /// The content of a dialog in the middle of the window. Nothing else can be used.
    pub fn dialog(&self, ui: &mut Ui, size: Vec2) -> Ui {
        self.cover(ui);
        let all = ui.max_rect();
        let size = size.min(all.size() - vec2(24.0, 24.0));
        let rect = Align2::CENTER_CENTER.align_size_within_rect(size, all);
        let rect = Rect::from_min_size(rect.min.round(), rect.size());
        let frame = Frame::window(ui.style()).inner_margin(0);
        ui.painter().add(frame.paint(rect));
        let builder = UiBuilder::new().id_salt("dialog");
        let mut ui = ui.new_child(builder.max_rect(rect.shrink(20.0)));
        ui.shrink_clip_rect(rect);
        ui.spacing_mut().interact_size.y = 32.0;
        ui
    }

    /// Dim the window. Nothing below can be used.
    pub fn cover(&self, ui: &Ui) -> Response {
        let all = ui.max_rect();
        let shade = Color32::from_black_alpha(50);
        ui.painter().rect_filled(all, self.corner, shade);
        ui.interact(all, ui.scope_id().with("cover"), Sense::click_and_drag())
    }
}
