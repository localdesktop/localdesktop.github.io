//! What is around the files: the sidebar, the toolbar, the path and the footer.

use std::{
    fs,
    path::{Path, PathBuf},
};

use egui::{
    pos2, vec2, Align, Align2, Id, Key, Label, Layout, Popup, ProgressBar, Rect, RichText,
    ScrollArea, Sense, Spinner, Stroke, TextEdit, Ui,
};

use super::{folder::PLACES, part, view::ring, Browser, Command, Job, Sort};
use crate::android::desktop::shell::{
    icons, theme,
    widgets::{self, icon_button, menu_line, search_field, section, segments, sidebar_item},
    Shared,
};

pub const PATH: f32 = 32.0;
pub const FOOTER: f32 = 48.0;
/// From the end of a folder's name in the path to the next one.
const STEP: f32 = 22.0;
/// Quick jobs don't show up at all.
const JOB_SHOWS: f32 = 0.4;

impl Browser {
    pub fn side(&mut self, ui: &mut Ui) {
        let linux = self.tools.linux.clone();
        let known = PLACES.map(|(name, symbol)| (linux.home.join(name), symbol));
        let known = known.into_iter().filter(|(path, _)| {
            let host = linux.content(path);
            match path.ends_with("Desktop") {
                // Ours doesn't show the files there, and most people have none.
                true => has_files(&host),
                false => host.is_dir(),
            }
        });
        let mut favorites = vec![(linux.home.clone(), "home")];
        favorites.extend(known);
        let android = linux.shared.first().map(|it| (it.clone(), "phone"));
        let mut locations: Vec<_> = android.into_iter().collect();
        locations.push(("/".into(), "disk"));
        locations.push((linux.trash(), "trash"));
        ScrollArea::vertical().show(ui, |ui| {
            for (title, places) in [("Favorites", favorites), ("Locations", locations)] {
                section(ui, title);
                for (path, symbol) in places {
                    let name = self.name_of(&path);
                    let response = sidebar_item(ui, symbol, &name, self.place == path);
                    if self.drop_on(ui, response.rect, &path) {
                        ring(ui, response.rect);
                    }
                    if response.clicked() {
                        self.next = Some(path);
                    }
                }
                ui.add_space(12.0);
            }
        });
    }

    pub fn toolbar(&mut self, ui: &mut Ui, shared: &mut Shared, narrow: bool) {
        if narrow {
            let up = self.place.parent().is_some() && !self.in_trash();
            self.button(ui, Command::Up, up);
        } else {
            self.button(ui, Command::Back, !self.back.is_empty());
            self.button(ui, Command::Forward, !self.ahead.is_empty());
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if self.search.is_some() {
                self.search(ui, narrow);
            } else {
                self.button(ui, Command::Search, true);
            }
            if narrow && self.search.is_some() {
                return;
            }
            let more = icon_button(ui, "more", "More");
            Popup::menu(&more).show(|ui| self.more(ui, shared));
            if !narrow {
                let list = &mut shared.settings.files.list;
                let all = [("grid", "As a grid", true), ("list", "As a list", true)];
                if let Some(chosen) = segments(ui, &all, Some(usize::from(*list))) {
                    *list = chosen == 1;
                }
            }
            ui.add_space(4.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add_space(4.0);
                if self.typed_path.is_some() {
                    return self.path_field(ui);
                }
                let title = RichText::new(self.name_of(&self.place)).heading();
                ui.add(Label::new(title).truncate());
                if !self.writable && self.listing.is_ok() {
                    ui.add_space(4.0);
                    ui.label(RichText::new("Read only").small().weak());
                }
            });
        });
    }

    fn button(&mut self, ui: &mut Ui, command: Command, enabled: bool) {
        let (symbol, name, _) = command.look();
        let button = ui.add_enabled_ui(enabled, |ui| icon_button(ui, symbol, name));
        let button = button.inner;
        if button.clicked() {
            self.asked.push(command);
        }
        if !enabled {
            // Otherwise the row below takes the click, and moves the window.
            ui.interact(button.rect, button.id.with("off"), Sense::click());
        }
    }

    fn search(&mut self, ui: &mut Ui, narrow: bool) {
        let Some(mut words) = self.search.clone() else {
            return;
        };
        if icon_button(ui, "close", "Stop searching").clicked() {
            return self.stop_search();
        }
        let id = Id::unique("search files");
        let is_new = ui.ctx().read_response(id).is_none();
        let width = if narrow { ui.available_width() } else { 200.0 };
        let response = search_field(ui, id, &mut words, width);
        if is_new {
            response.request_focus();
        }
        if response.changed() {
            self.search_for(words);
        }
        if ui.input(|it| it.key_pressed(Key::Escape)) {
            self.stop_search();
        } else if response.lost_focus() && ui.input(|it| it.key_pressed(Key::Enter)) {
            self.asked.push(Command::Open);
        }
    }

    fn path_field(&mut self, ui: &mut Ui) {
        let Some(mut path) = self.typed_path.take() else {
            return;
        };
        let id = Id::unique("path of the folder");
        let is_new = ui.ctx().read_response(id).is_none();
        let field = TextEdit::singleline(&mut path)
            .id(id)
            .cursor_at_end(true)
            .align(Align2::LEFT_CENTER);
        let response = ui.add_sized(vec2(ui.available_width() - 8.0, 28.0), field);
        if is_new {
            response.request_focus();
        }
        if response.lost_focus() && ui.input(|it| it.key_pressed(Key::Enter)) {
            let home = self.linux().home.clone();
            let path = match path.trim().strip_prefix('~') {
                Some(rest) => home.join(rest.trim_start_matches('/')),
                None => self.place.join(path.trim()),
            };
            if self.linux().content(&path).is_dir() {
                // Without a slash at its end.
                self.next = Some(path.components().collect());
                return;
            }
            self.tell(ui, "This folder doesn't exist");
        } else if !response.lost_focus() {
            self.typed_path = Some(path);
        }
    }

    /// This folder and those above it, up to one with a name of its own.
    pub fn folders(&self) -> Vec<PathBuf> {
        let start = [self.linux().trash(), self.linux().home.clone()];
        let start = start.into_iter().chain(self.linux().shared.clone());
        let start = start.filter(|it| self.place.starts_with(it));
        let start = start.max_by_key(|it| it.components().count());
        let start = start.unwrap_or("/".into());
        let above = self.place.ancestors().take_while(|it| *it != start);
        let mut folders: Vec<PathBuf> = above.map(Path::to_owned).collect();
        folders.push(start);
        folders
    }

    /// A row to go to one of them.
    pub fn path(&mut self, ui: &mut Ui, folders: Vec<PathBuf>) {
        let palette = theme::palette(ui.visuals());
        let all = ui.max_rect();
        let line = Stroke::new(1.0, palette.line);
        ui.painter().hline(all.x_range(), all.top() + 0.5, line);
        let room = all.shrink2(vec2(14.0, 0.0));
        let whole = ui.interact(room, ui.scope_id().with("room"), Sense::click());
        if whole.clicked() {
            self.asked.push(Command::TypePath);
        }

        // From the last one, until there is no room.
        let mut left = room.width();
        let mut parts = Vec::new();
        for path in folders {
            let (name, font) = (self.name_of(&path), theme::small_font());
            let name = widgets::line(ui, name, font, palette.muted, room.width() - 12.0);
            left -= name.size().x + STEP;
            if left < 0.0 && !parts.is_empty() {
                break;
            }
            parts.push((path, name));
        }
        let mut x = room.left();
        let last = parts.len() - 1;
        for (index, (path, name)) in parts.into_iter().rev().enumerate() {
            let size = vec2(name.size().x + 12.0, room.height());
            let rect = Rect::from_min_size(pos2(x, room.top()), size);
            let response = ui.interact(rect, ui.scope_id().with(&path), Sense::click());
            let drop = self.drop_on(ui, rect, &path);
            let ground = rect.shrink2(vec2(0.0, 4.0));
            widgets::ground(ui, &response, ground, palette.text, drop);
            let at = rect.center() - name.size() / 2.0;
            ui.painter().galley(at, name, palette.muted);
            if index < last {
                let at = rect.right_center() + vec2((STEP - 12.0) / 2.0, 0.0);
                icons::paint(ui, "forward", at, 10.0, palette.muted);
                if response.clicked() {
                    self.next = Some(path);
                }
            }
            x += rect.width() + STEP - 12.0;
        }
    }

    fn more(&mut self, ui: &mut Ui, shared: &mut Shared) {
        self.menu_of(ui, &self.folder_commands());
        widgets::menu_gap(ui);
        let view = &mut shared.settings.files;
        for (sort, text) in [
            (Sort::Name, "By name"),
            (Sort::Size, "By size"),
            (Sort::Modified, "By date"),
        ] {
            let symbol = match (view.sort == sort, view.backwards) {
                (false, _) => "",
                (true, false) => "down",
                (true, true) => "chevron up",
            };
            if menu_line(ui, Some(symbol), text, "") {
                view.sort_by(sort);
            }
        }
    }

    /// Whether something is going on or went wrong.
    pub fn has_footer(&mut self, ui: &Ui) -> bool {
        let now = ui.input(|it| it.time);
        self.notice.take_if(|(_, until)| *until <= now);
        if let Some((_, until)) = &self.notice {
            let rest = std::time::Duration::from_secs_f64(until - now);
            ui.ctx().request_repaint_after(rest);
        }
        self.notice.is_some() || self.shows_job()
    }

    fn shows_job(&self) -> bool {
        self.job.as_ref().is_some_and(Job::is_slow)
    }

    pub fn footer(&mut self, ui: &mut Ui) {
        let palette = theme::palette(ui.visuals());
        let all = ui.max_rect();
        let line = Stroke::new(1.0, palette.line);
        ui.painter().hline(all.x_range(), all.top() + 0.5, line);
        let mut ui = part(ui, "line", all.shrink2(vec2(20.0, 0.0)));
        let shows_job = self.shows_job();
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let Some(job) = self.job.as_ref().filter(|_| shows_job) else {
                if let Some((text, _)) = &self.notice {
                    let width = ui.available_width();
                    let text = widgets::line(ui, text.clone(), theme::font(), palette.text, width);
                    ui.label(text);
                }
                return;
            };
            job.show(ui);
        });
    }
}

impl Job {
    pub fn is_slow(&self) -> bool {
        self.start.elapsed().as_secs_f32() > JOB_SHOWS
    }

    /// In a row: what it does, how far it is and a button to stop it. Returns whether that was
    /// clicked.
    pub fn show(&self, ui: &mut Ui) -> bool {
        let palette = theme::palette(ui.visuals());
        ui.label(self.label);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let stops = ui.button("Cancel").clicked();
            if stops {
                self.cancel();
            }
            ui.visuals_mut().extreme_bg_color = palette.line;
            match self.progress() {
                Some(part) => ui.add(
                    ProgressBar::new(part)
                        .desired_width(ui.available_width() - 8.0)
                        .desired_height(6.0)
                        .fill(palette.accent),
                ),
                None => ui.add(Spinner::new().size(16.0).color(palette.muted)),
            };
            stops
        })
        .inner
    }
}

fn has_files(folder: &Path) -> bool {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names = files.map(|it| it.file_name());
    names.any(|it| !it.to_string_lossy().starts_with('.'))
}
