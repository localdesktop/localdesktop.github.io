//! What search found, below the field of the launcher.

use egui::{
    text_edit::TextEditState, vec2, Align2, FontId, Image, Key, Modifiers, Popup, Rect, Response,
    ScrollArea, Sense, Ui, UiBuilder, Vec2,
};

use super::{
    file_icons, icons,
    launcher::{field, Launcher, MARGIN},
    markdown, theme, widgets, Shared,
};
use crate::android::desktop::{
    pictures,
    search::{Block, Found, Icon},
};

const ROW: f32 = 40.0;
const TITLE: f32 = 32.0;
const PICTURE: f32 = 24.0;
/// Of the list, if there is something to read next to it.
const LIST: f32 = 420.0;
/// The keys for the first actions.
const KEYS: [&str; 2] = ["Enter", "Ctrl+Enter"];

/// All about something that was found, and what can be done with it.
pub struct Details {
    /// Its block.
    source: String,
    found: Found,
    /// The chosen one of the actions.
    action: usize,
}

/// A block, and a place in it.
type Place = (usize, usize);

enum Wish {
    /// The number of the action.
    Do(Place, usize),
    Details(Place),
    /// Ask only the source of this block.
    Only(usize),
}

impl Launcher {
    /// There is something to read next to the list.
    pub(super) fn is_wide(&self) -> bool {
        let has_details = |it: &Block| it.found.iter().any(|it| !it.detail.is_empty());
        self.search.only.is_some()
            && self.details.is_none()
            && self.search.blocks.iter().any(has_details)
    }

    /// How many rows of this block are shown.
    fn count(&self, block: &Block) -> usize {
        match self.search.only {
            Some(_) => block.found.len(),
            None => block.found.len().min(block.most),
        }
    }

    /// Of the chosen row.
    fn place(&self) -> Option<Place> {
        let blocks = self.search.blocks.iter().enumerate();
        let mut rows = blocks.flat_map(|(at, it)| (0..self.count(it)).map(move |row| (at, row)));
        rows.nth(self.row)
    }

    /// The keys that don't type.
    pub(super) fn result_keys(&mut self, ui: &Ui, shared: &mut Shared, enter: bool) {
        let pressed = |modifiers, key| ui.input_mut(|it| it.consume_key(modifiers, key));
        let by = isize::from(pressed(Modifiers::NONE, Key::ArrowDown))
            - isize::from(pressed(Modifiers::NONE, Key::ArrowUp));
        self.scrolls |= by != 0;
        let second = pressed(Modifiers::COMMAND, Key::Enter);
        let does = enter || second;
        let escape = pressed(Modifiers::NONE, Key::Escape);
        if let Some(details) = &mut self.details {
            let last = details.found.actions.len().saturating_sub(1);
            details.action = details.action.saturating_add_signed(by).min(last);
            let action = if second { 1 } else { details.action };
            let back = [Key::ArrowLeft, Key::Backspace];
            if back.map(|it| pressed(Modifiers::NONE, it)).contains(&true) || escape {
                self.details = None;
            } else if does {
                self.act(ui, shared, action);
            }
            return;
        }

        self.open &= !escape;
        let rows: usize = self.search.blocks.iter().map(|it| self.count(it)).sum();
        self.row = self.row.saturating_add_signed(by);
        self.row = self.row.min(rows.saturating_sub(1));
        if self.query.is_empty() && pressed(Modifiers::NONE, Key::Backspace) {
            self.search.leave();
        }
        let only = pressed(Modifiers::NONE, Key::Tab);
        let cursor = TextEditState::load(ui.ctx(), field()).and_then(|it| it.cursor.char_range());
        let at_end = cursor.is_none_or(|it| it.primary.index.0 == self.query.chars().count());
        let details = pressed(Modifiers::COMMAND, Key::K)
            || at_end && pressed(Modifiers::NONE, Key::ArrowRight);
        let Some(place) = self.place() else { return };
        if does {
            self.wish(ui, shared, Wish::Do(place, second.into()));
        } else if details {
            self.wish(ui, shared, Wish::Details(place));
        } else if only {
            self.wish(ui, shared, Wish::Only(place.0));
        }
    }

    fn wish(&mut self, ui: &Ui, shared: &mut Shared, wish: Wish) {
        let ((block, row), action) = match wish {
            Wish::Do(place, action) => (place, Some(action)),
            Wish::Details(place) => (place, None),
            Wish::Only(block) => {
                let Block { id, title, .. } = &self.search.blocks[block];
                self.search.only.get_or_insert((id.clone(), title.clone()));
                return;
            }
        };
        let block = &self.search.blocks[block];
        let found = block.found[row].clone();
        let action = action.filter(|_| !found.asks);
        self.details = Some(Details {
            source: block.id.clone(),
            found,
            action: 0,
        });
        if let Some(action) = action {
            self.act(ui, shared, action);
        }
    }

    /// With what the details are about.
    fn act(&mut self, ui: &Ui, shared: &mut Shared, action: usize) {
        let Some(Details { source, found, .. }) = self.details.take() else {
            return;
        };
        let Some(choice) = found.actions.get(action) else {
            return;
        };
        if self
            .search
            .choose(ui.ctx(), shared, (&source, &found), choice)
        {
            self.query.clear();
        }
    }

    pub(super) fn results(&mut self, ui: &mut Ui, rect: Rect, shared: &mut Shared) {
        if self.details.is_some() {
            return self.show_details(ui, rect, shared);
        }
        let mut list = rect;
        if self.is_wide() && rect.width() > LIST * 1.5 {
            list.max.x = list.left() + LIST;
            let side = rect.with_min_x(list.right() + MARGIN);
            let chosen = self.place();
            if let Some((block, row)) = chosen {
                let found = &self.search.blocks[block].found[row];
                let mut ui = ui.new_child(UiBuilder::new().max_rect(side));
                let area = ScrollArea::vertical().id_salt((&found.id, row));
                area.auto_shrink(false).show(&mut ui, |ui| {
                    about(ui, found);
                    ui.add_space(MARGIN);
                });
            }
        }
        let is_empty = |it: &Block| it.found.is_empty() && it.message.is_empty();
        if self.search.blocks.iter().all(is_empty) {
            let text = match (self.search.is_busy(), self.query.trim()) {
                (true, _) => "Searching",
                (_, "") => "",
                _ => "Nothing found",
            };
            let color = theme::palette(ui.visuals()).muted;
            let align = Align2::CENTER_CENTER;
            widgets::text(ui, list, align, text, theme::font(), color);
            return;
        }

        let chosen = self.place();
        let scrolls = std::mem::take(&mut self.scrolls);
        let mut wish = None;
        let mut ui = ui.new_child(UiBuilder::new().max_rect(list));
        let area = ScrollArea::vertical().id_salt("results");
        area.auto_shrink(false).show(&mut ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (index, block) in self.search.blocks.iter().enumerate() {
                let count = self.count(block);
                let opens = count < block.found.len();
                if self.search.only.is_none() && heading(ui, block, opens) {
                    wish = Some(Wish::Only(index));
                }
                for (at, found) in block.found[..count].iter().enumerate() {
                    let place = (index, at);
                    let is_chosen = chosen == Some(place);
                    let asked = ui.push_id((&block.id, at), |ui| {
                        row(ui, found, is_chosen, is_chosen && scrolls, place)
                    });
                    wish = wish.take().or(asked.inner);
                }
                if !block.message.is_empty() {
                    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
                    let color = theme::palette(ui.visuals()).muted;
                    let room = rect.shrink2(vec2(MARGIN, 0.0));
                    let align = Align2::LEFT_CENTER;
                    widgets::text(ui, room, align, &block.message, theme::font(), color);
                }
            }
            ui.add_space(MARGIN);
        });
        if let Some(wish) = wish {
            self.wish(&ui, shared, wish);
        }
    }

    fn show_details(&mut self, ui: &mut Ui, rect: Rect, shared: &mut Shared) {
        let Some(details) = &self.details else { return };
        let scrolls = std::mem::take(&mut self.scrolls);
        let (mut back, mut chosen) = (false, None);
        let mut inner = ui.new_child(UiBuilder::new().max_rect(rect));
        let area = ScrollArea::vertical().id_salt("details");
        area.auto_shrink(false).show(&mut inner, |ui| {
            back = widgets::icon_button(ui, "back", "Back").clicked();
            about(ui, &details.found);
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            for (index, choice) in details.found.actions.iter().enumerate() {
                let is_chosen = index == details.action;
                let response = ground(ui, is_chosen, is_chosen && scrolls);
                let room = response.rect.shrink2(vec2(MARGIN, 0.0));
                let palette = theme::palette(ui.visuals());
                let keys = KEYS.get(index).copied().unwrap_or_default();
                let (align, font) = (Align2::RIGHT_CENTER, theme::small_font());
                let width = widgets::text(ui, room, align, keys, font, palette.muted);
                let room = room.with_max_x(room.right() - width - 8.0);
                let align = Align2::LEFT_CENTER;
                widgets::text(ui, room, align, &choice.name, theme::font(), palette.text);
                if response.clicked() {
                    chosen = Some(index);
                }
            }
            ui.add_space(MARGIN);
        });
        if back {
            self.details = None;
        } else if let Some(action) = chosen {
            self.act(ui, shared, action);
        }
    }
}

/// Returns whether it was clicked to see all of them.
fn heading(ui: &mut Ui, block: &Block, opens: bool) -> bool {
    let sense = if opens {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), TITLE), sense);
    let palette = theme::palette(ui.visuals());
    let room = rect.shrink2(vec2(MARGIN, 0.0));
    let font = theme::bold(theme::SMALL_TEXT);
    widgets::text(
        ui,
        room,
        Align2::LEFT_CENTER,
        &block.title,
        font,
        palette.muted,
    );
    if opens {
        let (align, font) = (Align2::RIGHT_CENTER, theme::small_font());
        widgets::text(ui, room, align, "Show all", font, palette.link);
    }
    response.clicked()
}

/// A line to press, as high as a finger needs.
fn ground(ui: &mut Ui, chosen: bool, scrolls: bool) -> Response {
    let size = vec2(ui.available_width(), ROW);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let color = theme::palette(ui.visuals()).text;
    widgets::ground(ui, &response, rect.shrink2(vec2(0.0, 1.0)), color, chosen);
    if scrolls {
        // With the title above the first one.
        ui.scroll_to_rect(rect.with_min_y(rect.top() - TITLE), None);
    }
    response
}

fn row(ui: &mut Ui, found: &Found, chosen: bool, scrolls: bool, place: Place) -> Option<Wish> {
    let response = ground(ui, chosen, scrolls);
    let mut wish = response.clicked().then_some(Wish::Do(place, 0));
    Popup::context_menu(&response).show(|ui| {
        for (index, choice) in found.actions.iter().enumerate() {
            let keys = KEYS.get(index).copied().unwrap_or_default();
            if widgets::menu_line(ui, None, &choice.name, keys) {
                wish = Some(Wish::Do(place, index));
            }
        }
    });
    if !ui.is_rect_visible(response.rect) {
        return wish;
    }
    let palette = theme::palette(ui.visuals());
    let mut room = response.rect.shrink2(vec2(MARGIN, 0.0));
    let center = room.left_center() + vec2(PICTURE / 2.0, 0.0);
    icon(
        ui,
        found,
        Rect::from_center_size(center, Vec2::splat(PICTURE)),
    );
    room.min.x += PICTURE + 10.0;
    if chosen || !found.detail.is_empty() {
        let arrow = room
            .with_min_x(room.right() - ROW)
            .translate(vec2(MARGIN, 0.0));
        let opens = ui.interact(arrow, response.id.with("details"), Sense::click());
        icons::paint(ui, "forward", arrow.center(), 14.0, palette.muted);
        if opens.clicked() {
            wish = Some(Wish::Details(place));
        }
        room.max.x = arrow.left();
    }
    let (align, font) = (Align2::RIGHT_CENTER, theme::small_font());
    let note = room.with_min_x(room.right() - room.width() / 3.0);
    room.max.x -= widgets::text(ui, note, align, &found.note, font.clone(), palette.muted) + 8.0;
    let align = Align2::LEFT_CENTER;
    let title = widgets::text(ui, room, align, &found.title, theme::font(), palette.text);
    room.min.x += title + 10.0;
    let about = found.about.lines().next().unwrap_or_default();
    widgets::text(ui, room, align, about, font, palette.muted);
    wish
}

/// All there is to read.
fn about(ui: &mut Ui, found: &Found) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
        icon(ui, found, rect);
        ui.vertical(|ui| {
            ui.heading(&found.title);
            // Mostly the start of what follows.
            let about = Some(&found.about).filter(|_| found.detail.is_empty());
            for text in about.into_iter().chain([&found.note]) {
                if !text.is_empty() {
                    ui.weak(text);
                }
            }
        });
    });
    ui.add_space(4.0);
    ui.label(markdown::layout(ui, &found.detail));
}

fn icon(ui: &Ui, found: &Found, rect: Rect) {
    let size = rect.width();
    match &found.icon {
        Icon::Symbol(symbol) => {
            let color = theme::palette(ui.visuals()).link;
            icons::paint(ui, symbol, rect.center(), size * 0.8, color);
        }
        Icon::File(is_folder, symbol) => {
            let picture = file_icons::picture(ui.ctx(), *is_folder, symbol, size);
            Image::new(&picture).paint_at(ui, rect);
        }
        Icon::Picture(name) => pictures::paint(ui.painter(), &[name], &found.title, rect),
        Icon::Text(text) => {
            let color = theme::palette(ui.visuals()).text;
            let (at, font) = (rect.center(), FontId::proportional(size * 0.8));
            ui.painter()
                .text(at, Align2::CENTER_CENTER, text, font, color);
        }
    }
}
