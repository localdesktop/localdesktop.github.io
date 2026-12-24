//! What is around the files: the sidebar, the toolbar, the path and the footer.

use std::path::{Path, PathBuf};

use egui::{
    pos2, vec2, Align, Align2, Id, Key, Label, Layout, Popup, ProgressBar, Rect, Response,
    RichText, ScrollArea, Sense, Spinner, Stroke, TextEdit, Ui, UiBuilder,
};
use wayland_server::protocol::wl_data_device_manager::DndAction;

use super::{
    connect::Connect,
    dialogs::Dialog,
    network, part,
    view::{is_mouse, ring},
    Browser, Command, Job, Sort, View,
};
use crate::android::{
    bridges::{self, Bridge},
    desktop::{
        server::Files,
        shell::{
            clipboard, icons, theme,
            widgets::{
                self, icon_button, menu_line, search_field, section, segments, sidebar_item,
                sidebar_offer, TabWish,
            },
            Shared,
        },
    },
};

pub const PATH: f32 = 32.0;
pub const FOOTER: f32 = 48.0;
/// From the end of a folder's name in the path to the next one.
const STEP: f32 = 22.0;
/// Quick jobs don't show up at all.
const JOB_SHOWS: f32 = 0.4;

impl Browser {
    /// The open folders, for clicks and to drop files there.
    pub fn strip(&mut self, ui: &Ui, strip: Rect) -> Option<TabWish> {
        let palette = theme::palette(ui.visuals());
        let line = Stroke::new(1.0, palette.line);
        ui.painter()
            .hline(strip.x_range(), strip.bottom() - 0.5, line);
        let places: Vec<_> = self.tabs.iter().map(|it| it.place.clone()).collect();
        let titles: Vec<_> = places.iter().map(|it| self.name_of(it)).collect();
        let (active, color) = (self.active, palette.text);
        widgets::tabs(ui, strip, &titles, active, color, |ui, index, tab| {
            if self.drop_on(ui, tab, &places[index]) {
                ring(ui, tab);
            }
        })
    }

    pub fn side(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let view = &mut shared.settings.files;
        let linux = self.tools.linux.clone();
        let favorites = view.favorites.iter().filter_map(|it| {
            // Without a slash at its end.
            let path: PathBuf = linux.home.join(it).components().collect();
            let host = linux.content(&path);
            let symbol = match self.tools.folder_symbol(&path) {
                _ if path == linux.home => "home",
                "" => "folder",
                it => it,
            };
            host.is_dir().then_some((path, symbol))
        });
        let favorites: Vec<_> = favorites.collect();
        let volumes = bridges::volumes();
        let mut locations = vec![(linux.shared[0].clone(), "phone")];
        locations.extend(volumes.iter().map(|it| (it.path.clone(), "disk")));
        locations.push(("/".into(), "disk"));
        let servers = network::servers(&linux);
        locations.extend(servers.iter().map(|(it, _)| (network::top(it), "cable")));
        locations.push((linux.trash(), "trash"));
        self.moved
            .take_if(|_| !ui.input(|it| it.pointer.any_down()));
        ScrollArea::vertical().show(ui, |ui| {
            for (title, places) in [("Favorites", favorites), ("Locations", locations)] {
                section(ui, title);
                let kept = title == "Favorites";
                for (path, symbol) in places {
                    let name = self.name_of(&path);
                    let chosen = self.tab().place == path || self.moved.as_ref() == Some(&path);
                    let is_volume = volumes.iter().any(|it| it.path == path);
                    let server = network::server(&path);
                    let is_off = match server {
                        Some(it) => !network::is_reached(it),
                        None => (is_volume || symbol == "phone") && !Bridge::Files.is_on(),
                    };
                    let line = match is_off {
                        true => sidebar_offer(ui, symbol, &name, chosen, "Connect"),
                        false => sidebar_item(ui, symbol, &name, chosen),
                    };
                    if kept {
                        self.order(ui, &line, &path, view);
                    }
                    if self.drop_on(ui, line.rect, &path) {
                        ring(ui, line.rect);
                    }
                    if is_volume && !is_off {
                        let end = line.rect.with_min_x(line.rect.right() - 32.0);
                        let mut end = ui.new_child(UiBuilder::new().max_rect(end));
                        if icon_button(&mut end, "eject", "Eject").clicked() {
                            // Apps can't.
                            bridges::open(&shared.android_app, &bridges::STORAGE);
                        }
                    }
                    Popup::context_menu(&line).show(|ui| {
                        let (symbol, text, _) = Command::OpenInTab.look();
                        if menu_line(ui, Some(symbol), text, "") {
                            self.open_tab(path.clone());
                        }
                        // What was set up in rclone itself may be used elsewhere, too.
                        let is_ours = |(it, address): &(String, String)| {
                            Some(&**it) == server && !address.is_empty()
                        };
                        let goes = kept || servers.iter().any(is_ours);
                        if goes && menu_line(ui, Some("close"), "Remove from sidebar", "") {
                            view.favorites.retain(|it| linux.home.join(it) != path);
                            if let Some(server) = server {
                                network::forget(&self.tools, server);
                            }
                        }
                    });
                    if line.middle_clicked() {
                        self.open_tab(path);
                    } else if line.clicked() {
                        if is_off && server.is_none() {
                            bridges::connect(&shared.android_app, Bridge::Files, None);
                        }
                        self.next = Some(path);
                    }
                }
                if kept {
                    self.new_favorite(ui, view);
                } else if sidebar_item(ui, "plus", "Connect to server", false).clicked() {
                    self.dialog = Some(Dialog::Connect(Connect::default()));
                    self.sidebar = false;
                }
                ui.add_space(12.0);
            }
        });
    }

    /// Drag a line of the sidebar to another place. A finger has to rest on it first.
    fn order(&mut self, ui: &Ui, line: &Response, path: &Path, view: &mut View) {
        let starts = match is_mouse(ui) {
            true => line.interact(Sense::DRAG).drag_started(),
            false => line.secondary_clicked(),
        };
        if starts {
            self.moved = Some(path.to_owned());
            // It doesn't stay below the pointer, and the others don't scroll.
            ui.ctx().stop_dragging();
        }
        let at = ui.input(|it| it.pointer.latest_pos());
        let here = at.is_some_and(|it| line.rect.y_range().contains(it.y));
        let Some(moved) = self.moved.as_ref().filter(|it| here && *it != path) else {
            return;
        };
        let home = &self.linux().home;
        if let (Some(from), Some(to)) = (view.place_of(home, moved), view.place_of(home, path)) {
            let moved = view.favorites.remove(from);
            view.favorites.insert(to, moved);
            Popup::close_all(ui.ctx());
        }
    }

    /// Where a folder that isn't in the sidebar can be dropped to keep it there.
    fn new_favorite(&mut self, ui: &mut Ui, view: &mut View) {
        let linux = &self.tools.linux;
        let Some(dragged) = &mut self.dragged else {
            return;
        };
        let Some(Files::Here(files)) = dragged.files.get() else {
            return;
        };
        let [folder] = &files[..] else { return };
        if view.place_of(&linux.home, folder).is_some() || !linux.content(folder).is_dir() {
            return;
        }
        let (symbol, text, _) = Command::Keep.look();
        let line = sidebar_item(ui, symbol, text, false).rect;
        if line.contains(dragged.at) {
            ring(ui, line);
            dragged.action = DndAction::Copy;
            if dragged.dropped {
                view.keep(&linux.home, folder);
            }
        }
    }

    pub fn toolbar(&mut self, ui: &mut Ui, shared: &mut Shared, narrow: bool) {
        if narrow {
            let up = self.tab().above(self.linux()).is_some();
            self.button(ui, Command::Up, up);
        } else {
            self.button(ui, Command::Back, !self.tab().back.is_empty());
            self.button(ui, Command::Forward, !self.tab().ahead.is_empty());
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if self.tab().search.is_some() {
                self.search(ui, narrow);
            } else {
                self.button(ui, Command::Search, true);
            }
            if narrow && self.tab().search.is_some() {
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
                if self.tab().typed_path.is_some() {
                    return self.path_field(ui);
                }
                let title = RichText::new(self.name_of(&self.tab().place)).heading();
                ui.add(Label::new(title).truncate());
                let tab = self.tab();
                if !tab.writable && tab.listing.is_ok() && tab.gate.is_none() {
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
        let tab = &mut self.tabs[self.active];
        let Some(mut words) = tab.search.clone() else {
            return;
        };
        if icon_button(ui, "close", "Stop searching").clicked() {
            return tab.stop_search();
        }
        let id = Id::unique("search files");
        let is_new = ui.ctx().read_response(id).is_none();
        let width = if narrow { ui.available_width() } else { 200.0 };
        let response = search_field(ui, id, &mut words, width);
        if is_new {
            response.request_focus();
        }
        if response.changed() {
            tab.search_for(words, self.view.hidden_files, &self.tools);
        }
        if ui.input(|it| it.key_pressed(Key::Escape)) {
            tab.stop_search();
        } else if response.lost_focus() && ui.input(|it| it.key_pressed(Key::Enter)) {
            self.asked.push(Command::Open);
        }
    }

    fn path_field(&mut self, ui: &mut Ui) {
        let tab = &mut self.tabs[self.active];
        let Some(mut path) = tab.typed_path.take() else {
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
            let linux = &self.tools.linux;
            let path = match path.trim().strip_prefix('~') {
                Some(rest) => linux.home.join(rest.trim_start_matches('/')),
                None => tab.place.join(path.trim()),
            };
            if network::server(&path).is_some() || linux.content(&path).is_dir() {
                // Without a slash at its end.
                self.next = Some(path.components().collect());
                return;
            }
            self.tell(ui, "This folder doesn't exist");
        } else if !response.lost_focus() || clipboard::is_open(ui.ctx()) {
            tab.typed_path = Some(path);
        }
    }

    /// This folder and those above it, up to one with a name of its own.
    pub fn folders(&self) -> Vec<PathBuf> {
        let start = [self.linux().trash(), self.linux().home.clone()];
        let start = start.into_iter().chain(self.linux().shared.clone());
        let start = start.chain(bridges::volumes().into_iter().map(|it| it.path));
        let place = &self.tab().place;
        let start = start.chain(network::server(place).map(network::top));
        let start = start.filter(|it| place.starts_with(it));
        let start = start.max_by_key(|it| it.components().count());
        let start = start.unwrap_or("/".into());
        let above = place.ancestors().take_while(|it| *it != start);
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
                if response.middle_clicked() {
                    self.open_tab(path);
                } else if response.clicked() {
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

impl View {
    /// Of a folder in the sidebar.
    pub fn place_of(&self, home: &Path, folder: &Path) -> Option<usize> {
        self.favorites.iter().position(|it| home.join(it) == folder)
    }

    pub fn keep(&mut self, home: &Path, folder: &Path) {
        let folder = folder.strip_prefix(home).unwrap_or(folder);
        // The settings can't hold other names.
        self.favorites.extend(folder.to_str().map(Into::into));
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
