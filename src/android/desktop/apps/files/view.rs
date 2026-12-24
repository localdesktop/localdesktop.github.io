//! The files themselves, as a grid of pictures or as a list.

use std::path::{Path, PathBuf};

use egui::{
    emath::GuiRounding as _, pos2, vec2, Align2, Color32, Id, Popup, Pos2, Rect, Response,
    ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2,
};
use wayland_server::protocol::wl_data_device_manager::DndAction;

use super::{network, part, tab::Gate, words, Browser, Command, File, Sort, Task};
use crate::android::{
    bridges::{self, Bridge, State},
    desktop::{
        pictures,
        server::{Files, Selection},
        shell::{clipboard, file_icons, icons, launcher, theme, widgets, Action, Shared},
    },
};

pub const MARGIN: f32 = 10.0;
pub const TILE: Vec2 = vec2(120.0, 132.0);
pub const TILE_PICTURE: f32 = 72.0;
const HEADER: f32 = 32.0;
const ROW: f32 = 32.0;
const ROW_PICTURE: f32 = 22.0;
/// On a phone: for fingers, with two lines of text.
const TALL_ROW: f32 = 56.0;
const TALL_ROW_PICTURE: f32 = 36.0;
const MODIFIED: f32 = 128.0;
const SIZE: f32 = 80.0;
/// Between the columns.
const GAP: f32 = 24.0;
/// How far a finger that rested on a file moves before it drags it.
const SLOP: f32 = 8.0;

/// Where each file is.
pub struct Layout {
    pub origin: Pos2,
    pub cell: Vec2,
    pub columns: usize,
    /// On the desktop, where they fill one column after the other. Elsewhere 0: they fill rows,
    /// as many as it takes.
    pub rows: usize,
    pub list: bool,
    pub tall: bool,
}

impl Layout {
    pub fn cell(&self, index: usize) -> Rect {
        let (row, column) = match self.rows {
            0 => (index / self.columns, index % self.columns),
            rows => (index % rows, index / rows),
        };
        let corner = self.origin + self.cell * vec2(column as f32, row as f32);
        Rect::from_min_size(corner, self.cell)
    }

    fn at(&self, at: Pos2, count: usize) -> Option<usize> {
        let place = (at - self.origin) / self.cell;
        if place.x < 0.0 || place.y < 0.0 || place.x >= self.columns as f32 {
            return None;
        }
        let (row, column) = (place.y as usize, place.x as usize);
        let index = match self.rows {
            0 => row * self.columns + column,
            rows if row >= rows => return None,
            rows => column * rows + row,
        };
        // Between tiles there is room to start a rubber band.
        let gap = if self.list { 0.0 } else { 4.0 };
        (index < count && self.cell(index).shrink(gap).contains(at)).then_some(index)
    }

    /// The size of a picture.
    fn picture(&self) -> f32 {
        match (self.list, self.tall) {
            (false, _) => TILE_PICTURE,
            (true, false) => ROW_PICTURE,
            (true, true) => TALL_ROW_PICTURE,
        }
    }
}

impl Browser {
    /// Returns whether they are scrolled.
    pub fn files(&mut self, ui: &mut Ui, shared: &mut Shared, narrow: bool) -> bool {
        let mut all = ui.max_rect();
        if let Some(gate) = self.tab().gate {
            self.closed(ui, shared, gate);
            return false;
        }
        let list = narrow || self.view.list;
        if list && !narrow {
            let (header, below) = all.split_top_bottom_at_y(all.top() + HEADER);
            self.header(&mut part(ui, "header", header), shared);
            all = below;
        }
        let mut layout = Layout {
            origin: all.min + vec2(MARGIN, 4.0),
            cell: vec2(
                all.width() - 2.0 * MARGIN,
                if narrow { TALL_ROW } else { ROW },
            ),
            columns: 1,
            rows: 0,
            list,
            tall: narrow,
        };
        if !list {
            let room = all.width() - 2.0 * MARGIN;
            layout.columns = (room / TILE.x).max(1.0) as usize;
            layout.cell = vec2((room / layout.columns as f32).floor(), TILE.y);
        }
        let columns = layout.columns;
        let page = columns * (all.height() / layout.cell.y) as usize;
        self.grid = [usize::from(columns > 1), columns, page];

        let tab = self.tab();
        let rows = tab.shown.len().div_ceil(layout.columns);
        let height = (rows as f32 * layout.cell.y + 2.0 * MARGIN).max(all.height());
        let mut area = ScrollArea::vertical()
            .id_salt(tab.opened)
            .auto_shrink(false);
        if tab.reveal && tab.cursor.is_none() {
            area = area.vertical_scroll_offset(0.0);
        }
        let mut inner = part(ui, "area", all);
        let shown = area.show_viewport(&mut inner, |ui, viewport| {
            let (_, content) = ui.allocate_space(vec2(all.width(), height));
            layout.origin.y += content.top() - all.top();
            let response = self.touch(ui, shared, content, &layout);
            self.drop_in(ui, all, &layout);
            let first = ((viewport.top() / layout.cell.y) as usize).saturating_sub(1);
            let last = (viewport.bottom() / layout.cell.y) as usize + 1;
            let visible =
                first * layout.columns..(last * layout.columns).min(self.tab().shown.len());
            for index in visible {
                self.file(ui, index, &layout);
            }
            self.scroll(ui, &layout);
            self.band(ui, &layout);
            Popup::context_menu(&response).show(|ui| self.menu(ui, shared));
        });
        self.empty(ui, all);
        shown.state.clamped_offset().y > 0.0
    }

    /// In place of the files, as long as Android doesn't show them.
    fn closed(&self, ui: &mut Ui, shared: &mut Shared, gate: Gate) {
        let waits = Bridge::Files.state() == State::Waiting;
        let (text, button) = match gate {
            Gate::Connect if waits => (bridges::waiting(), "Connect"),
            Gate::Connect => (Bridge::Files.about().text, "Connect"),
            Gate::Restart => ("Android shows it after a restart", "Restart"),
        };
        let palette = theme::palette(ui.visuals());
        let top = (ui.available_height() / 2.0 - 90.0).max(8.0);
        ui.add_space(top);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            let (rect, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
            icons::paint(ui, "phone", rect.center(), 48.0, palette.muted);
            ui.colored_label(palette.muted, text);
            ui.spacing_mut().interact_size.y = 40.0;
            if widgets::primary_button(ui, button).clicked() {
                self.open_gate(shared);
            }
        });
    }

    fn empty(&self, ui: &Ui, all: Rect) {
        let tab = self.tab();
        let text = match &tab.listing {
            Err(problem) => problem,
            _ if !tab.shown.is_empty() => return,
            _ if tab.search.as_ref().is_some_and(|it| !it.is_empty()) => "Nothing found",
            Ok(_) => "Empty",
        };
        let color = theme::palette(ui.visuals()).muted;
        let font = theme::font();
        ui.painter()
            .text(all.center(), Align2::CENTER_CENTER, text, font, color);
    }

    /// Clicks, taps and drags on the files and in between.
    pub fn touch(
        &mut self,
        ui: &mut Ui,
        shared: &mut Shared,
        content: Rect,
        layout: &Layout,
    ) -> Response {
        let (pointer, mouse) = (ui.input(|it| it.pointer.latest_pos()), is_mouse(ui));
        // Without `FOCUSABLE`, which would make Enter a click.
        let sense = if mouse {
            Sense::CLICK | Sense::DRAG
        } else {
            Sense::CLICK
        };
        let response = ui.interact(content, ui.scope_id().with("files"), sense);
        let tab = &mut self.tabs[self.active];
        let count = tab.shown.len();
        let hit = |at: Option<Pos2>| at.and_then(|it| layout.at(it, count));
        let file = hit(pointer.or(response.interact_pointer_pos())).map(|it| tab.shown[it].clone());

        if response.clicked() && tab.renaming.is_none() {
            let modifiers = ui.input(|it| it.modifiers);
            tab.picking &= !mouse;
            match &file {
                Some(file) if tab.picking || modifiers.ctrl => {
                    if !tab.selected.remove(&file.path) {
                        tab.selected.insert(file.path.clone());
                    }
                    tab.cursor = Some(file.path.clone());
                    tab.anchor = tab.cursor.clone();
                    tab.picking &= !tab.selected.is_empty();
                }
                Some(file) if modifiers.shift => tab.select_to(&file.path),
                Some(file) => tab.select_only(&file.path),
                None => {
                    tab.selected.clear();
                    tab.picking = false;
                }
            }
            // One tap is enough, and the second of two must not open it again.
            let opens = response.double_clicked() == mouse && !tab.picking;
            if opens && file.is_some() {
                self.asked.push(Command::Open);
            }
        }
        if response.secondary_clicked() {
            match &file {
                Some(file) if !tab.selected.contains(&file.path) => tab.select_only(&file.path),
                None => tab.selected.clear(),
                _ => {}
            }
            tab.picking = !mouse && file.is_some();
            self.held = tab.picking;
            // From now on that finger doesn't scroll.
            ui.ctx().stop_dragging();
        }

        let (down, from) = ui.input(|it| (it.pointer.any_down(), it.pointer.press_origin()));
        self.held &= down;
        let moved = from
            .zip(pointer)
            .is_some_and(|(it, at)| it.distance(at) > SLOP);
        let mut drags = response.drag_started_by(egui::PointerButton::Primary);
        if self.held && moved {
            self.held = false;
            tab.picking = false;
            drags = true;
            Popup::close_all(ui.ctx());
        }
        if drags {
            match hit(from).map(|it| tab.shown[it].clone()) {
                Some(file) => {
                    if !tab.selected.contains(&file.path) {
                        tab.select_only(&file.path);
                    }
                    let pixels = (layout.picture() * ui.pixels_per_point()).round() as u32;
                    let app = file.app.as_ref();
                    let app = app.and_then(|it| pictures::get(ui.ctx(), &it.icon, TILE_PICTURE));
                    let picture = app.or_else(|| self.thumbnails.get(&file, pixels));
                    let picture = picture.unwrap_or_else(|| {
                        file_icons::picture(ui.ctx(), file.is_folder, file.symbol, TILE_PICTURE)
                    });
                    let files = tab.selection().into_iter().map(|it| it.path);
                    shared.actions.push(Action::Drag(files.collect(), picture));
                }
                None => {
                    if !ui.input(|it| it.modifiers.ctrl) {
                        tab.selected.clear();
                    }
                    self.band = Some(from.unwrap_or_default() - layout.origin.to_vec2());
                }
            }
        }
        if !down {
            self.band = None;
        }
        if let (true, Some(folder)) = (response.middle_clicked(), file) {
            if folder.is_folder && !self.is_desktop {
                self.open_tab(folder.path);
            }
        }
        response
    }

    /// What is dragged goes to the folder under the pointer, or else to the one that is shown.
    pub fn drop_in(&mut self, ui: &Ui, visible: Rect, layout: &Layout) {
        let at = self.dragged.as_ref().map(|it| it.at);
        let Some(at) = at.filter(|it| visible.contains(*it)) else {
            return;
        };
        let tab = self.tab();
        let over = layout.at(at, tab.shown.len()).map(|it| &tab.shown[it]);
        let folder = over.filter(|it| it.is_folder).map(|it| it.path.clone());
        let shown = folder.is_none();
        let folder = folder.unwrap_or_else(|| tab.place.clone());
        if self.drop_on(ui, visible, &folder) && shown {
            ring(ui, visible);
        }
    }

    /// Bring the cursor into sight.
    fn scroll(&mut self, ui: &Ui, layout: &Layout) {
        let tab = &mut self.tabs[self.active];
        if !std::mem::take(&mut tab.reveal) {
            return;
        }
        if let Some(index) = tab.index_of(&tab.cursor) {
            ui.scroll_to_rect(layout.cell(index).expand(MARGIN), None);
        }
    }

    /// The rubber band.
    pub fn band(&mut self, ui: &Ui, layout: &Layout) {
        let Some((from, to)) = self.band.zip(ui.input(|it| it.pointer.latest_pos())) else {
            return;
        };
        let band = Rect::from_two_pos(from + layout.origin.to_vec2(), to);
        let tab = &mut self.tabs[self.active];
        for (index, file) in tab.shown.iter().enumerate() {
            let covered = layout.cell(index).shrink(6.0).intersects(band);
            if covered {
                tab.selected.insert(file.path.clone());
            } else if !ui.input(|it| it.modifiers.ctrl) {
                tab.selected.remove(&file.path);
            }
        }
        let palette = theme::palette(ui.visuals());
        let fill = palette.accent.gamma_multiply(0.15);
        let line = Stroke::new(1.0, palette.link);
        ui.painter().rect(band, 2.0, fill, line, StrokeKind::Inside);
        ui.scroll_to_rect(Rect::from_center_size(to, Vec2::splat(24.0)), None);
    }

    pub fn file(&mut self, ui: &mut Ui, index: usize, layout: &Layout) {
        let cell = layout.cell(index);
        let tab = self.tab();
        let file = &tab.shown[index];
        let path = file.path.clone();
        let mut palette = theme::palette(ui.visuals());
        let mut selected = tab.selected.contains(&path);
        if self.drop.as_ref() == Some(&path) {
            palette = theme::palette(&ui.ctx().global_style().visuals);
            selected = true;
        }
        let row = match (layout.list, selected) {
            (true, true) => palette.chosen,
            (true, false) if index % 2 == 1 && !layout.tall => palette.soft,
            _ => Color32::TRANSPARENT,
        };
        ui.painter().rect_filled(cell, theme::SMALL_CORNER, row);

        let is_cut = match &self.copied {
            Some(Selection::Ours(it)) => it.cut && it.files.contains(&path),
            _ => false,
        };
        let strength = if is_cut || file.is_dotfile() {
            0.5
        } else {
            1.0
        };
        let picture = match (layout.list, layout.tall) {
            (false, _) => pos2(cell.center().x, cell.top() + 12.0 + TILE_PICTURE / 2.0),
            (true, false) => pos2(cell.left() + 21.0, cell.center().y),
            (true, true) => pos2(cell.left() + 26.0, cell.center().y),
        };
        let picture = Rect::from_center_size(picture, Vec2::splat(layout.picture()));
        if selected && !layout.list {
            let fill = palette.text.gamma_multiply(0.1);
            ui.painter().rect_filled(picture.expand(4.0), 8.0, fill);
        }
        let file = file.clone();
        self.picture(ui, &file, picture, strength);

        let text = if layout.list {
            cell.with_min_x(picture.right() + 10.0)
        } else {
            cell.shrink2(vec2(8.0, 0.0))
                .with_min_y(picture.bottom() + 7.0)
        };
        if self
            .tab()
            .renaming
            .as_ref()
            .is_some_and(|it| it.path == path)
        {
            return self.rename_field(ui, text, layout.list);
        }
        let (color, muted, ground) = match selected {
            true => (palette.on_chosen, palette.on_chosen, palette.chosen),
            false => (palette.text, palette.muted, Color32::TRANSPARENT),
        };
        let color = color.gamma_multiply(strength);
        if !layout.list {
            let (at, width) = (text.center_top(), text.width());
            if self.is_desktop && !selected {
                shade(ui, file.title(), at, width);
            }
            widgets::caption(ui, file.title().into(), color, ground, at, width);
        } else if layout.tall {
            let name = widgets::line(
                ui,
                file.title().into(),
                theme::font(),
                color,
                text.width() - 8.0,
            );
            ui.painter()
                .galley(pos2(text.left(), cell.top() + 10.0), name, color);
            let date = match file.modified {
                0 => String::new(),
                it => words::Date::new(it).in_words(),
            };
            let about = match file.is_folder {
                true => date,
                false if date.is_empty() => words::size(file.size),
                false => format!("{date}, {}", words::size(file.size)),
            };
            let about = widgets::line(ui, about, theme::small_font(), muted, text.width() - 8.0);
            ui.painter()
                .galley(pos2(text.left(), cell.top() + 31.0), about, muted);
        } else {
            let [name, size, modified] = columns(text);
            let put = |rect, align, words: &str, color| {
                widgets::text(ui, rect, align, words, theme::font(), color);
            };
            put(name, Align2::LEFT_CENTER, file.title(), color);
            if !file.is_folder {
                let size_in_words = words::size(file.size);
                put(size, Align2::RIGHT_CENTER, &size_in_words, muted);
            }
            if file.modified > 0 {
                let date = words::Date::new(file.modified).in_words();
                put(modified, Align2::LEFT_CENTER, &date, muted);
            }
        }
    }

    pub fn picture(&mut self, ui: &Ui, file: &File, rect: Rect, strength: f32) {
        if let Some(app) = &file.app {
            let mut painter = ui.painter().clone();
            painter.multiply_opacity(strength);
            return pictures::paint(&painter, &[&app.icon], &app.name, rect);
        }
        let tint = Color32::WHITE.gamma_multiply(strength);
        let pixels = (rect.width() * ui.pixels_per_point()).round();
        if let Some(thumbnail) = self.thumbnails.get(file, pixels as u32) {
            let size = thumbnail.resolution_vec2();
            let size = size * (rect.width() / size.max_elem()).min(1.0 / ui.pixels_per_point());
            let place = Align2::CENTER_CENTER.align_size_within_rect(size, rect);
            let place = place.round_to_pixels(ui.pixels_per_point());
            egui::Image::new(&thumbnail)
                .corner_radius(3)
                .tint(tint)
                .paint_at(ui, place);
        } else {
            let picture = file_icons::picture(ui.ctx(), file.is_folder, file.symbol, rect.width());
            let place = rect.round_to_pixels(ui.pixels_per_point());
            egui::Image::new(&picture).tint(tint).paint_at(ui, place);
        }
        if file.is_link {
            let radius = (rect.width() * 0.16).max(6.0);
            let at = rect.right_bottom() - Vec2::splat(radius);
            let palette = theme::palette(ui.visuals());
            ui.painter()
                .circle(at, radius, palette.paper, Stroke::new(1.0, palette.line));
            icons::paint(ui, "open", at, radius * 1.3, palette.text);
        }
    }

    fn rename_field(&mut self, ui: &mut Ui, room: Rect, list: bool) {
        let tab = &mut self.tabs[self.active];
        let Some(renaming) = &mut tab.renaming else {
            return;
        };
        let id = Id::unique("rename a file");
        let fresh = std::mem::take(&mut renaming.fresh);
        if fresh {
            // Its extension stays, unless that is changed too. Only a field with focus keeps this.
            use egui::text::{CCursor, CCursorRange};
            let end = super::jobs::split_name(&renaming.name).0.chars().count();
            let mut state = egui::text_edit::TextEditState::default();
            let range = CCursorRange::two(CCursor::new(0), CCursor::new(end));
            state.cursor.set_char_range(Some(range));
            state.store(ui.ctx(), id);
            ui.memory_mut(|it| it.request_focus(id));
        }
        // Over the name, which doesn't move.
        let (mut rect, font, align) = match list {
            true => {
                let size = vec2(room.width(), 28.0);
                let rect = Rect::from_center_size(room.center(), size);
                let rect = rect.translate(vec2(-6.0, 0.0));
                (rect, theme::font(), Align2::LEFT_CENTER)
            }
            false => {
                let size = vec2(room.width() + 8.0, 22.0);
                let rect = Rect::from_min_size(room.min - vec2(4.0, 4.0), size);
                (rect, theme::small_font(), Align2::CENTER_CENTER)
            }
        };
        rect.max.x = rect.max.x.min(rect.min.x + 320.0);
        let field = TextEdit::singleline(&mut renaming.name)
            .id(id)
            .font(font)
            .align(align)
            .background_color(theme::palette(ui.visuals()).paper)
            .margin(vec2(6.0, 3.0));
        ui.spacing_mut().interact_size.y = rect.height();
        let response = ui.put(rect, field);
        if clipboard::is_open(ui.ctx()) || launcher::is_shown(ui.ctx()) {
            return;
        }
        if ui.input(|it| it.key_pressed(egui::Key::Escape)) {
            tab.renaming = None;
        } else if !response.has_focus() {
            self.finish_renaming(ui);
        }
    }

    /// Of the list. A click sorts by it.
    fn header(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let palette = theme::palette(ui.visuals());
        let all = ui.max_rect();
        let line = Stroke::new(1.0, palette.line);
        ui.painter().hline(all.x_range(), all.bottom() - 0.5, line);
        let left = all.left() + MARGIN + 21.0 + ROW_PICTURE / 2.0 + 10.0;
        let names = [
            ("Name", Sort::Name),
            ("Size", Sort::Size),
            ("Modified", Sort::Modified),
        ];
        let rects = columns(all.with_min_x(left).with_max_x(all.right() - MARGIN));
        for ((name, sort), rect) in names.into_iter().zip(rects) {
            let response = ui.interact(rect, ui.scope_id().with(name), Sense::click());
            let chosen = self.view.sort == sort;
            let (color, font) = match chosen {
                true => (palette.text, theme::bold(theme::SMALL_TEXT)),
                false => (palette.muted, theme::small_font()),
            };
            let align = match sort {
                Sort::Size => Align2::RIGHT_CENTER,
                _ => Align2::LEFT_CENTER,
            };
            let at = align.pos_in_rect(&rect);
            let text = ui.painter().text(at, align, name, font, color);
            if chosen {
                let symbol = if self.view.backwards {
                    "chevron up"
                } else {
                    "down"
                };
                icons::paint(
                    ui,
                    symbol,
                    text.right_center() + vec2(10.0, 0.5),
                    10.0,
                    color,
                );
            }
            if response.clicked() {
                shared.settings.files.sort_by(sort);
            }
        }
    }

    /// Files can be dropped here, into this folder. Returns whether some are about to be.
    pub fn drop_on(&mut self, ui: &Ui, here: Rect, folder: &Path) -> bool {
        let linux = self.tools.linux.clone();
        let Some(dragged) = self.dragged.as_mut().filter(|it| here.contains(it.at)) else {
            return false;
        };
        let to_trash = folder == linux.trash();
        dragged.action = match dragged.files.get() {
            _ if !linux.may_change(folder) => DndAction::empty(),
            Some(Files::Here(files)) => {
                let same_disk = |it: &Path| linux.is_shared(it) == linux.is_shared(folder);
                let same_server = |it: &Path| network::server(it) == network::server(folder);
                let fits = |it: &PathBuf| {
                    !linux.shared.contains(it) && same_server(it) && (to_trash || same_disk(it))
                };
                // Thousands of files are in few folders, and looking at those takes time.
                let mut folders = files.chunk_by(|one, next| one.parent() == next.parent());
                let moves = dragged.may_move
                    && files.iter().all(fits)
                    && folders.all(|it| linux.may_move(&it[0]));
                let moves = moves && (to_trash || !ui.input(|it| it.modifiers.ctrl));
                if files.is_empty()
                    || files.iter().any(|it| folder.starts_with(it))
                    || moves && files.iter().all(|it| it.parent() == Some(folder))
                {
                    DndAction::empty()
                } else if moves {
                    DndAction::Move
                } else {
                    DndAction::Copy
                }
            }
            _ => DndAction::Copy,
        };
        if to_trash {
            dragged.action &= DndAction::Move;
        }
        let takes = !dragged.action.is_empty();
        self.drop = takes.then(|| folder.to_owned());
        takes
    }

    /// Take the files that were dropped.
    pub fn take(&mut self) {
        let dragged = self.dragged.as_ref().filter(|it| it.dropped);
        let Some((dragged, folder)) = dragged.zip(self.drop.clone()) else {
            return;
        };
        let cut = dragged.action == DndAction::Move;
        match dragged.files.get().cloned() {
            Some(Files::Here(files)) => self.bring(files, cut, folder),
            Some(Files::Received(files)) => {
                self.tasks.push_back(Task::Receive(files, folder));
            }
            None => {}
        }
    }
}

/// Fingers scroll, and mice drag. Before a finger is down there is no pointer.
pub fn is_mouse(ui: &Ui) -> bool {
    let touch = |it: &egui::Event| matches!(it, egui::Event::Touch { .. });
    ui.input(|it| {
        it.pointer.latest_pos().is_some() && !it.any_touches() && !it.events.iter().any(touch)
    })
}

/// Below a name on the desktop, which has to be readable on any picture.
pub fn shade(ui: &Ui, name: &str, at: Pos2, width: f32) {
    let color = Color32::from_black_alpha(90);
    for by in [
        vec2(0.0, 1.0),
        vec2(-1.0, 0.5),
        vec2(1.0, 0.5),
        vec2(0.0, 2.0),
    ] {
        widgets::caption(ui, name.into(), color, Color32::TRANSPARENT, at + by, width);
    }
}

/// Around where files are about to be dropped, even in a window without the focus.
pub fn ring(ui: &Ui, rect: Rect) {
    let palette = theme::palette(&ui.ctx().global_style().visuals);
    let line = Stroke::new(2.0, palette.accent);
    ui.painter()
        .rect_stroke(rect, theme::SMALL_CORNER, line, StrokeKind::Inside);
}

impl super::View {
    pub fn sort_by(&mut self, sort: Sort) {
        self.backwards = self.sort == sort && !self.backwards;
        self.sort = sort;
    }
}

/// Name, size and date in a line of the list.
fn columns(line: Rect) -> [Rect; 3] {
    let modified = line.right() - MODIFIED;
    let size = modified - GAP - SIZE;
    [
        line.with_max_x(size - GAP),
        line.with_min_x(size).with_max_x(modified - GAP),
        line.with_min_x(modified),
    ]
}
