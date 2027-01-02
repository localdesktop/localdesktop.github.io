//! All apps, and a field to search everything: see `search`.

use std::sync::Arc;

use egui::{
    emath::easing, lerp, pos2, vec2, Align2, Area, Color32, Context, Event, EventFilter, Frame, Id,
    Key, LayerId, Modifiers, Order, Popup, Rect, ScrollArea, Sense, TextEdit, Ui, UiBuilder, Vec2,
};

use super::{clipboard::Before, icons, results::Details, theme, widgets, Action, Shared};
use crate::android::desktop::{
    apps::{files, settings::Page},
    entries::{is_new_window, Entry},
    pictures::{self, host_path},
    search::Search,
    server::Server,
    settings::{DockPosition, Settings},
    windows::{Content, Window, WindowId},
};

/// Seconds to come and go.
const ANIMATION: f32 = 0.14;
const SIZE: Vec2 = vec2(600.0, 480.0);
/// With what there is to read about the chosen one next to the list.
const WIDE: f32 = 920.0;
pub(super) const MARGIN: f32 = 12.0;
const FIELD: f32 = 40.0;
const TILE: Vec2 = vec2(100.0, 104.0);
const PICTURE: f32 = 48.0;
/// Above the apps of Android.
const TITLE: f32 = 36.0;

pub struct Launcher {
    pub open: bool,
    was_open: bool,
    /// The id of the one it opened on.
    pub screen: i32,
    pub(super) search: Search,
    pub(super) query: String,
    /// The app chosen with the arrow keys.
    selected: Option<usize>,
    /// The same of what was found, where one always is.
    pub(super) row: usize,
    /// Enter was pressed in the pass of the last letter, which wasn't looked for yet.
    enters: bool,
    /// All about one of them, instead of the others.
    pub(super) details: Option<Details>,
    /// What is chosen has to come into view.
    pub(super) scrolls: bool,
    before: Option<Before>,
    /// The scale the pictures were asked for at.
    prepared: f32,
}

pub(super) fn field() -> Id {
    Id::unique("launcher search")
}

/// It has the keys for now, and then the field that had them before gets them back.
pub fn is_shown(ctx: &Context) -> bool {
    let layer = LayerId::new(Order::Foreground, Id::unique("launcher"));
    ctx.memory(|it| it.areas().is_visible(&layer))
}

impl Launcher {
    pub fn new() -> Self {
        Self {
            open: false,
            was_open: false,
            screen: 0,
            search: Search::new(),
            query: String::new(),
            selected: None,
            row: 0,
            enters: false,
            details: None,
            scrolls: false,
            before: None,
            prepared: 0.0,
        }
    }

    pub fn show(&mut self, ctx: &Context, server: &Server, shared: &mut Shared) {
        let opened = self.open && !self.was_open;
        self.was_open = self.open;
        let id = Id::unique("launcher");
        let shown =
            ctx.animate_bool_with_time_and_easing(id, self.open, ANIMATION, easing::cubic_out);
        if opened {
            self.screen = server.pointer_screen().id;
            self.before = Some(Before::new(ctx));
            shared.entries.refresh(ctx);
            self.search.open(ctx, shared);
            self.clear();
        }
        let scale = ctx.pixels_per_point();
        if std::mem::replace(&mut self.prepared, scale) != scale {
            // They are there when it opens.
            for entry in shared.entries.all() {
                pictures::prepare(ctx, &entry.icon, PICTURE);
            }
        }
        if shown == 0.0 {
            return self.search.rest(ctx);
        }

        let screen = server.screen(self.screen);
        let area = screen.work_area();
        let room = area.shrink(theme::GAP);
        let wide = room.width() >= WIDE && self.is_wide();
        let wide = ctx.animate_bool_with_time(id.with("wide"), wide, ANIMATION);
        let size = vec2(lerp(SIZE.x..=WIDE, wide), SIZE.y).min(room.size());
        let position = super::dock::position(screen, &shared.settings);
        let corner = match position {
            DockPosition::Bottom => pos2(room.center().x - size.x / 2.0, room.bottom() - size.y),
            DockPosition::Left => pos2(room.left(), room.center().y - size.y / 2.0),
            DockPosition::Right => pos2(room.right() - size.x, room.center().y - size.y / 2.0),
        };
        let sheet = Rect::from_min_size(screen.snap(corner), size);
        let up = server.lift(screen, sheet.expand(theme::GAP), 0.0);
        let slide = match position {
            DockPosition::Bottom => vec2(0.0, 12.0 * (1.0 - shown)),
            DockPosition::Left => vec2(-12.0 * (1.0 - shown), 0.0),
            DockPosition::Right => vec2(12.0 * (1.0 - shown), 0.0),
        };
        let sheet = sheet.translate(slide - vec2(0.0, up));

        // It covers the windows too, so that a click there closes it and does nothing else.
        Area::new(id)
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .constrain(false)
            .interactable(self.open)
            .fade_in(false)
            .show(ctx, |ui| {
                ui.set_opacity(shown);
                ui.set_clip_rect(area);
                let outside = ui.allocate_rect(area, Sense::click());
                if outside.is_pointer_button_down_on() {
                    self.open = false;
                }
                ui.interact(sheet, id.with("sheet"), Sense::click());
                let frame = Frame::window(ui.style()).inner_margin(0);
                ui.painter().add(frame.paint(sheet));
                let inner = sheet.shrink(MARGIN);
                let end = server.in_sight(screen).bottom() - MARGIN;
                let inner = inner.with_max_y(inner.bottom().min(end));
                let mut ui = ui.new_child(UiBuilder::new().max_rect(inner));
                // A click on the dock may come from a finger, which has no keys to type with.
                let by_key = opened && !ctx.input(|it| it.pointer.any_released());
                let asked = shared.actions.len();
                self.content(&mut ui, inner, server, shared, by_key);
                let stays = |it: &Action| matches!(it, Action::Pin(_));
                self.open &= shared.actions[asked..].iter().all(stays);
            });
        // Now, since something may be pasted next.
        if let Some(before) = self.before.take_if(|_| !self.open) {
            before.give_back(ctx, field());
        }
    }

    fn content(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        server: &Server,
        shared: &mut Shared,
        focus: bool,
    ) {
        let (field, grid) = rect.split_top_bottom_at_y(rect.top() + FIELD);
        let grid = grid.with_min_y(grid.top() + 8.0);
        // Scrolls out of sight at the edge of the sheet, not above it.
        let grid = grid.with_max_y(grid.bottom() + MARGIN);
        let columns = (grid.width() / TILE.x).floor().max(1.0) as usize;
        if self.open && !Popup::is_any_open(ui.ctx()) {
            self.keys(ui, shared, columns, focus);
        }
        self.field(ui, field);
        if self.searches() {
            if self.search.update(ui.ctx(), &self.query, server, shared) {
                (self.row, self.details, self.scrolls) = (0, None, true);
            }
            return self.results(ui, grid, shared);
        }
        let (found, linux) = all(shared);

        let tile = vec2(grid.width() / columns as f32, TILE.y);
        let top = |row: usize| {
            let below = row >= linux.div_ceil(columns) && linux < found.len();
            row as f32 * tile.y + if below { TITLE } else { 0.0 }
        };
        let (last, _) = cell(found.len() - 1, linux, columns);
        let height = top(last) + tile.y + MARGIN;
        let mut ui = ui.new_child(UiBuilder::new().max_rect(grid));
        let area = ScrollArea::vertical().auto_shrink(false);
        area.show_viewport(&mut ui, |ui, viewport| {
            ui.set_height(height);
            let start = ui.min_rect().min;
            let place = |index: usize| {
                let (row, column) = cell(index, linux, columns);
                Rect::from_min_size(start + vec2(column as f32 * tile.x, top(row)), tile)
            };
            if linux < found.len() {
                let at = place(linux).min - vec2(-8.0, TITLE / 2.0);
                let (align, font) = (Align2::LEFT_CENTER, theme::bold_font());
                let color = theme::palette(ui.visuals()).text;
                ui.painter().text(at, align, "Android apps", font, color);
            }
            if std::mem::take(&mut self.scrolls) {
                ui.scroll_to_rect(place(self.selected.unwrap_or(0)), None);
            }
            for (index, entry) in found.iter().enumerate() {
                let rect = place(index);
                if !viewport.translate(start.to_vec2()).intersects(rect) {
                    continue;
                }
                app_tile(ui, rect, entry, self.selected == Some(index), shared);
            }
        });
    }

    /// The keys that don't type.
    fn keys(&mut self, ui: &mut Ui, shared: &mut Shared, columns: usize, focus: bool) {
        let types = |it: &Event| {
            matches!(
                it,
                Event::Text(_)
                    | Event::Key {
                        key: Key::Backspace,
                        pressed: true,
                        ..
                    }
            )
        };
        let typed = ui.input(|it| it.events.iter().any(types));
        if focus || typed {
            ui.memory_mut(|it| it.request_focus(field()));
        }
        let pressed = |ui: &Ui, key| ui.input_mut(|it| it.consume_key(Modifiers::NONE, key));
        let now = pressed(ui, Key::Enter);
        let enter = std::mem::replace(&mut self.enters, now && typed) || now && !typed;
        if self.enters {
            ui.request_repaint();
        }
        if self.searches() {
            return self.result_keys(ui, shared, enter);
        }
        if pressed(ui, Key::Escape) {
            self.open = false;
        }
        let (mut by, mut rows) = (0, 0);
        for (key, step, row) in [
            (Key::ArrowLeft, -1, 0),
            (Key::ArrowRight, 1, 0),
            (Key::ArrowUp, 0, -1),
            (Key::ArrowDown, 0, 1),
        ] {
            if pressed(ui, key) {
                (by, rows) = (by + step, rows + row);
            }
        }
        if by == 0 && rows == 0 && !enter {
            return;
        }
        let (found, linux) = all(shared);
        let last = found.len().saturating_sub(1);
        if by != 0 || rows != 0 {
            let next = self.selected.map_or(0, |it| {
                let (row, column) = cell(it, linux, columns);
                let row = row.saturating_add_signed(rows);
                let mut cells = (0..found.len()).map(|it| (it, cell(it, linux, columns)));
                // The last row may be shorter.
                let above = cells.rfind(|(_, it)| it.0 == row && it.1 <= column);
                let start = above.map_or(it, |(index, _)| index);
                start.saturating_add_signed(by).min(last)
            });
            self.selected = Some(next);
            self.scrolls = true;
        }
        if enter {
            if let Some(entry) = found.get(self.selected.unwrap_or(0)) {
                shared.actions.push(entry.start(None));
            }
        }
    }

    /// Something was typed, or only one source is asked.
    fn searches(&self) -> bool {
        !self.query.trim().is_empty() || self.search.only.is_some()
    }

    fn field(&mut self, ui: &mut Ui, rect: Rect) {
        let palette = theme::palette(ui.visuals());
        ui.painter()
            .rect_filled(rect, theme::SMALL_CORNER, palette.soft);
        let mut text = rect
            .with_min_x(rect.left() + 38.0)
            .with_max_x(rect.right() - 44.0);
        let symbol = pos2(rect.left() + 20.0, rect.center().y);
        if let Some((_, source)) = &self.search.only {
            let name = self.search.pages.last().map_or(source, |it| &it.0);
            let (font, color) = (theme::small_font(), palette.on_chosen);
            let name = widgets::line(ui, name.clone(), font, color, text.width() / 2.0);
            let size = name.size() + vec2(16.0, 8.0);
            let chip = Align2::LEFT_CENTER.align_size_within_rect(size, text);
            ui.painter()
                .rect_filled(chip, theme::SMALL_CORNER, palette.chosen);
            ui.painter().galley(chip.min + vec2(8.0, 4.0), name, color);
            text.min.x = chip.right() + 8.0;
            let button = Rect::from_center_size(symbol, vec2(36.0, 36.0));
            let back = |ui: &mut Ui| widgets::icon_button(ui, "back", "Back");
            if ui.put(button, back).clicked() {
                self.search.leave();
            }
        } else {
            icons::paint(ui, "search", symbol, 18.0, palette.muted);
        }
        let edit = TextEdit::singleline(&mut self.query)
            .id(field())
            .hint_text("Search")
            .frame(Frame::NONE)
            // These don't leave the field.
            .event_filter(EventFilter {
                tab: true,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
            })
            .align(Align2::LEFT_CENTER);
        if ui.put(text, edit).changed() {
            self.selected = None;
            if let Some((word, rest)) = self.query.split_once(' ') {
                if self.search.enter(word) {
                    self.query = rest.into();
                }
            }
        }
        if !self.query.is_empty() || self.search.only.is_some() {
            let button =
                Rect::from_center_size(rect.right_center() - vec2(22.0, 0.0), vec2(36.0, 36.0));
            if ui
                .put(button, |ui: &mut Ui| {
                    widgets::icon_button(ui, "close", "Clear")
                })
                .clicked()
            {
                self.clear();
            }
        }
    }

    fn clear(&mut self) {
        self.query.clear();
        self.search.close();
        self.details = None;
        self.selected = None;
        self.enters = false;
        self.scrolls = true;
    }
}

/// And how many of them are for Linux. Those of Android follow.
fn all(shared: &Shared) -> (Vec<Arc<Entry>>, usize) {
    let mut all = shared.entries.all().to_vec();
    let linux = all.len();
    all.extend_from_slice(&shared.entries.android);
    (all, linux)
}

/// Keep it in the dock, or not anymore.
pub fn pin(entry: &Entry, settings: &Settings) -> (&'static str, Action) {
    let name = match settings.pinned.contains(&entry.id) {
        true => "Remove from dock",
        false => "Keep in dock",
    };
    (name, Action::Pin(entry.id.clone()))
}

/// The row and the column of an app. Those of Android start in a new row.
fn cell(index: usize, linux: usize, columns: usize) -> (usize, usize) {
    match index.checked_sub(linux) {
        None => (index / columns, index % columns),
        Some(index) => (linux.div_ceil(columns) + index / columns, index % columns),
    }
}

/// An app with its name.
fn app_tile(ui: &mut Ui, rect: Rect, entry: &Entry, selected: bool, shared: &mut Shared) {
    let response = ui.interact(rect, ui.scope_id().with(&entry.id), Sense::click());
    let color = theme::palette(ui.visuals()).text;
    let ground = rect.shrink(2.0);
    widgets::ground(ui, &response, ground, color, selected);
    let center = pos2(rect.center().x, rect.top() + 12.0 + PICTURE / 2.0);
    let picture = Rect::from_center_size(center, Vec2::splat(PICTURE));
    pictures::paint(ui.painter(), &[&entry.icon], &entry.name, picture);

    let width = ground.width() - 8.0;
    let below = pos2(rect.center().x, picture.bottom() + 6.0);
    widgets::caption(
        ui,
        entry.name.clone(),
        color,
        Color32::TRANSPARENT,
        below,
        width,
    );

    if response.clicked() && !response.double_clicked() {
        shared.actions.push(entry.start(None));
    }
    Popup::context_menu(&response).show(|ui| entry_menu(ui, entry, false, shared));
}

/// What can be done with an app, wherever it is shown.
fn entry_menu(ui: &mut Ui, entry: &Entry, is_open: bool, shared: &mut Shared) {
    if widgets::menu_item(ui, if is_open { "New window" } else { "Open" }) {
        shared.actions.push(entry.start_window());
    }
    let others = entry
        .actions
        .iter()
        .filter(|(name, _)| !is_new_window(name));
    for (name, command) in others {
        if widgets::menu_item(ui, name) {
            shared.actions.push(entry.run(command, None));
        }
    }
    let (text, action) = pin(entry, &shared.settings);
    if widgets::menu_item(ui, text) {
        shared.actions.push(action);
    }
    if let Some(is_there) = files::has_icon(&shared.settings, &entry.id) {
        let text = match is_there {
            true => "Remove from desktop",
            false => "Add to desktop",
        };
        if widgets::menu_item(ui, text) {
            shared.actions.push(Action::ToggleIcon(entry.id.clone()));
        }
    }
    let file = format!("/usr/share/applications/{}.desktop", entry.id);
    if host_path(&file).exists() && widgets::menu_item(ui, "Remove") {
        shared.removes = Some(entry.id.clone());
        shared.actions.push(Action::ShowSettings(Page::Apps));
    }
}

/// The menu of an app in the bar and the dock. Some have no entry, others no windows.
pub fn app_menu(ui: &mut Ui, entry: Option<&Entry>, windows: &[&Window], shared: &mut Shared) {
    if let Some(entry) = entry {
        entry_menu(ui, entry, !windows.is_empty(), shared);
    }
    if windows.is_empty() {
        return;
    }
    if entry.is_some() {
        widgets::menu_gap(ui);
    }
    let hangs = windows.iter().any(|it| shared.hanging.contains(&it.id));
    let is_linux = matches!(windows[0].content, Content::Client(_));
    if is_linux && (hangs || ui.input(|it| it.modifiers.alt)) {
        if widgets::menu_item(ui, "Force quit") {
            let (app, _) = shared.entries.app_of(windows[0]);
            shared.actions.push(Action::ForceQuit(app));
        }
    } else if widgets::menu_item(ui, "Quit") {
        let actions = windows.iter().map(|it| Action::Close(it.id));
        shared.actions.extend(actions);
    }
}

/// The windows of an app, to choose from.
pub fn window_list(
    ui: &mut Ui,
    windows: &[&Window],
    current: Option<WindowId>,
    actions: &mut Vec<Action>,
) {
    for window in windows {
        let symbol = if Some(window.id) == current {
            "check"
        } else {
            ""
        };
        if widgets::menu_line(ui, Some(symbol), &window.title(), "") {
            actions.push(Action::Raise(window.id));
        }
    }
}
