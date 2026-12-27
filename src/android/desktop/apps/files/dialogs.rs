//! Menus, and questions that need an answer.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        mpsc::{channel, Receiver},
        Arc,
    },
    thread,
    time::Instant,
};

use egui::{
    pos2, vec2, Align, Align2, Grid, Key, Label, Layout, Popup, Rect, RichText, ScrollArea, Sense,
    Ui,
};

use super::{
    connect::Connect,
    is_app_image,
    jobs::{self, weigh, Answer, Task},
    network::Network,
    part, types, words, Browser, Command, File,
};
use crate::android::desktop::{
    entries::Entry,
    pictures,
    server::URI_LIST,
    shell::{
        launcher,
        layout::Chrome,
        theme,
        widgets::{ground, menu_gap, menu_line, primary_button, switch, text},
        Shared,
    },
    xdg,
};
use crate::android::proot::account::hard_link;

pub enum Dialog {
    OpenWith {
        file: PathBuf,
        mime: String,
        /// The first ones say that they are `able` to open it.
        apps: Vec<Arc<Entry>>,
        able: usize,
        /// The next files of this type open with the same app.
        always: bool,
    },
    /// For good.
    Delete(Vec<PathBuf>),
    /// This name is taken. With whether the answer is for all others too, if there are any.
    Conflict(String, Option<bool>),
    Properties(Properties),
    Connect(Connect),
}

pub struct Properties {
    files: Vec<File>,
    lines: Vec<(&'static str, String)>,
    /// In bytes, and whether everything in folders was counted.
    size: (u64, bool),
    sizes: Receiver<(u64, bool)>,
    /// Whether it can be started, if that can be changed.
    runs: Option<bool>,
}

/// `None` is a line between groups.
type Item = Option<Command>;

impl Browser {
    /// For the selected files, or for the folder without any.
    pub fn menu(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let files = self.tab().selection();
        if files.is_empty() {
            return match self.is_desktop {
                true => self.desktop_menu(ui, shared),
                false => self.menu_of(ui, &self.folder_commands()),
            };
        }
        if self.in_trash() {
            let restore = [Some(Command::Restore), Some(Command::Delete)];
            let about = [None, Some(Command::Properties)];
            return self.menu_of(ui, &[restore, about].concat());
        }
        let changeable = self.may_change(&files);
        if let [File { app: Some(app), .. }] = &files[..] {
            launcher::app_menu(ui, Some(app), &[], shared);
            // That can already take it away from the desktop.
            if changeable && !self.is_desktop {
                menu_gap(ui);
                let (_, name, keys) = Command::Trash.look();
                if menu_line(ui, None, name, keys) {
                    self.asked.push(Command::Trash);
                }
            }
            return;
        }
        let one = if let [file] = &files[..] {
            Some(file)
        } else {
            None
        };
        let mut items: Vec<Item> = Vec::new();
        if files.len() == 1 || files.iter().all(|it| !it.is_folder) {
            items.push(Some(Command::Open));
        }
        if let Some(file) = one {
            if file.is_folder && !self.is_desktop {
                items.push(Some(Command::OpenInTab));
            }
            items.push(Some(match file.is_folder {
                true => Command::Terminal,
                false => Command::OpenWith,
            }));
            if self.is_program(file) {
                items.push(Some(Command::Run));
            }
        }
        if !items.is_empty() {
            items.push(None);
        }
        if changeable {
            items.push(Some(Command::Cut));
        }
        items.extend([Command::Copy, Command::CopyPath].map(Some));
        if files.iter().all(|it| !it.is_folder) {
            items.push(Some(Command::Share));
            if one.is_some() {
                items.extend([Command::OpenInAndroid, Command::SaveToAndroid].map(Some));
            }
            let mut names = files.iter().map(|it| it.name.to_lowercase());
            if names.all(|it| it.ends_with(".pdf")) {
                items.push(Some(Command::Print));
            }
        }
        let home = &self.linux().home;
        if one.is_some_and(|it| it.is_folder && self.view.place_of(home, &it.path).is_none()) {
            items.push(Some(Command::Keep));
        }
        if one.is_some_and(|it| it.is_folder && !self.is_desktop) {
            items.push(Some(Command::ShowOnDesktop));
        }
        if changeable {
            items.push(None);
            if one.is_some() {
                items.push(Some(Command::Rename));
            }
            let archives = files.iter().all(|it| types::is_archive(&it.name));
            items.push(Some(match archives {
                true => Command::Extract,
                false => Command::Compress,
            }));
            items.push(Some(match self.is_far() {
                true => Command::Delete,
                false => Command::Trash,
            }));
        }
        items.extend([None, Some(Command::Properties)]);
        self.menu_of(ui, &items);
    }

    pub(super) fn folder_commands(&self) -> Vec<Item> {
        if self.in_trash() {
            return vec![Some(Command::Empty)];
        }
        let mut items = Vec::new();
        if self.tab().writable {
            items.extend([Command::NewFolder, Command::NewFile, Command::Paste].map(Some));
            items.extend([Some(Command::FromAndroid), None]);
        }
        if self.is_far() {
            items.push(Some(Command::Refresh));
        }
        items.extend(
            [
                Command::Terminal,
                Command::SelectAll,
                Command::HiddenFiles,
                Command::Properties,
            ]
            .map(Some),
        );
        items
    }

    pub(super) fn menu_of(&mut self, ui: &mut Ui, items: &[Item]) {
        let copied = self.copied.as_ref();
        let can_paste = copied.is_some_and(|it| it.has(URI_LIST) || it.picture().is_some());
        for item in items {
            let Some(command) = *item else {
                menu_gap(ui);
                continue;
            };
            if self.is_far() && Command::NEAR.contains(&command) {
                continue;
            }
            let (mut symbol, name, keys) = command.look();
            let is_on = match command {
                Command::HiddenFiles => self.view.hidden_files,
                Command::ShowOnDesktop => {
                    let mut chosen = self.tab().selected.iter();
                    chosen.next() == self.on_desktop.as_ref()
                }
                _ => false,
            };
            if is_on {
                symbol = "check";
            }
            let enabled = command != Command::Paste || can_paste;
            ui.add_enabled_ui(enabled, |ui| {
                if menu_line(ui, Some(symbol), name, keys) {
                    self.asked.push(command);
                }
            });
        }
    }

    fn is_program(&self, file: &File) -> bool {
        let runs = self.linux().mode(&self.linux().content(&file.path)) & 0o100 != 0;
        !file.is_folder && (runs || is_app_image(&file.name))
    }

    pub fn dialog(&mut self, ui: &mut Ui, shared: &mut Shared, chrome: Chrome) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let (wanted, height) = match &dialog {
            Dialog::OpenWith { apps, .. } => {
                (340.0, 158.0 + 40.0 * (apps.len() as f32).clamp(1.0, 7.5))
            }
            Dialog::Delete(_) => QUESTION,
            Dialog::Conflict(_, None) => (280.0, 194.0),
            Dialog::Conflict(..) => (280.0, 234.0),
            Dialog::Connect(it) => (340.0, it.height()),
            Dialog::Properties(it) => {
                let more = if it.runs.is_some() { 1 } else { 0 };
                (360.0, 136.0 + 28.0 * (it.lines.len() + 1 + more) as f32)
            }
        };
        let mut ui = chrome.dialog(ui, vec2(wanted, height));
        let key = |key| {
            chrome.focused && !Popup::is_any_open(ui.ctx()) && ui.input(|it| it.key_pressed(key))
        };
        let (escape, enter) = (key(Key::Escape), key(Key::Enter));
        let done = match &mut dialog {
            Dialog::OpenWith {
                file,
                mime,
                apps,
                able,
                always,
            } => {
                let app = open_with(&mut ui, file, apps, *able, always);
                if let Some(app) = &app {
                    if *always {
                        xdg::set_app(self.linux(), mime, &app.id);
                    }
                    self.start(app, file, shared);
                }
                let cancel = buttons(&mut ui, |ui| {
                    let cancel = ui.button("Cancel").clicked();
                    let (_, name, _) = Command::OpenInAndroid.look();
                    let in_android = !self.is_far() && ui.button(name).clicked();
                    if in_android {
                        self.asked.push(Command::OpenInAndroid);
                    }
                    (cancel || in_android).then_some(())
                });
                app.is_some() || cancel.is_some() || escape
            }
            Dialog::Delete(files) => {
                let what = match &files[..] {
                    [file] => format!("“{}”", jobs::name(file)),
                    files => words::count(files.len(), "file", "files"),
                };
                let text = format!("Delete {what} forever?");
                let answer = confirm(&mut ui, &text, "Delete", chrome.focused);
                if answer == Some(true) {
                    self.tasks.push_back(Task::Delete(std::mem::take(files)));
                }
                answer.is_some()
            }
            Dialog::Conflict(name, for_all) => {
                let clicked = question(&mut ui, &format!("“{name}” is already there"), |ui| {
                    let answers = [
                        (primary_button(ui, "Keep both"), Answer::KeepBoth),
                        (ui.button("Replace"), Answer::Replace),
                        (ui.button("Skip"), Answer::Skip),
                    ];
                    if let Some(for_all) = for_all {
                        ui.checkbox(for_all, "For all");
                    }
                    let clicked = answers.into_iter().find(|(it, _)| it.clicked());
                    clicked.map(|(_, answer)| answer)
                });
                let answer = clicked.or(enter.then_some(Answer::KeepBoth));
                let answer = answer.or(escape.then_some(Answer::Skip));
                if let (Some(answer), Some(job)) = (answer, &self.job) {
                    let _ = job.answers.send((answer, for_all.unwrap_or(false)));
                }
                answer.is_some()
            }
            Dialog::Connect(it) => {
                let done = it.show(&mut ui, &self.tools, enter, escape);
                if let Some(Some(folder)) = &done {
                    self.next = Some(folder.clone());
                }
                done.is_some()
            }
            Dialog::Properties(it) => {
                self.show_properties(&mut ui, it);
                let close = buttons(&mut ui, |ui| ui.button("Close").clicked().then_some(()));
                close.is_some() || escape || enter
            }
        };
        if !done && self.dialog.is_none() {
            self.dialog = Some(dialog);
        }
    }

    /// Of these files, or of the open folder.
    pub fn properties(&self, mut files: Vec<File>) -> Dialog {
        let linux = self.linux();
        let place = &self.tab().place;
        let is_far = self.is_far();
        if files.is_empty() {
            files.extend(match is_far {
                true => Some(self.tools.named(place.clone(), true)),
                false => self.tools.describe(place),
            });
        }
        let mut lines = Vec::new();
        let mut runs = None;
        if let [file] = &files[..] {
            let host = linux.content(&file.path);
            let kind = match file.is_folder {
                true => "Folder".into(),
                false => self
                    .tools
                    .types
                    .describe(linux, &self.tools.types.of(linux, &file.path)),
            };
            lines.push(("Kind", kind));
            let real = linux.real(&file.path);
            if file.is_link {
                lines.push(("Leads to", real.to_string_lossy().into_owned()));
            }
            if let Some(folder) = file.path.parent() {
                lines.push(("In", folder.to_string_lossy().into_owned()));
            }
            if file.modified > 0 {
                lines.push(("Modified", words::Date::new(file.modified).in_words()));
            }
            let mode = linux.mode(&host);
            if !linux.is_shared(&real) && !is_far {
                let owner = linux
                    .record(&host)
                    .map_or(linux.user.uid, |(_, owner)| owner);
                let owner = match owner {
                    0 => "root".into(),
                    _ if owner == linux.user.uid => linux.user.name.clone(),
                    _ => owner.to_string(),
                };
                lines.push(("Owner", owner));
                lines.push(("Permissions", mode_in_letters(mode)));
                if !file.is_folder && linux.may_move(&real) {
                    runs = Some(mode & 0o100 != 0);
                }
            }
        }
        let (sender, sizes) = channel();
        let hosts: Vec<_> = files.iter().map(|it| linux.content(&it.path)).collect();
        let ctx = self.tools.ctx.clone();
        let far = is_far.then(|| (self.tools.clone(), files.clone()));
        thread::spawn(move || {
            if let Some((tools, files)) = far {
                let mut total = 0;
                let network = Network::new(&tools, || sender.send((0, false)).is_ok());
                let counted = files.iter().all(|it| {
                    let size = match it.is_folder {
                        true => network.size(&it.path).map(|(size, _)| size),
                        false => Ok(it.size),
                    };
                    size.map(|it| total += it).is_ok()
                });
                let _ = sender.send((total, counted));
                ctx.request_repaint();
                return;
            }
            let mut last = Instant::now();
            let mut total = 0;
            let mut linked = HashSet::new();
            let mut count = |host: &Path, size| {
                // A file with several hard links only takes up space once.
                if hard_link(host).is_none_or(|file| linked.insert(file)) {
                    total += size;
                }
                if last.elapsed().as_millis() < 100 {
                    return true;
                }
                last = Instant::now();
                ctx.request_repaint();
                sender.send((total, false)).is_ok()
            };
            hosts.iter().all(|it| weigh(it, &mut count));
            let _ = sender.send((total, true));
            ctx.request_repaint();
        });
        Dialog::Properties(Properties {
            files,
            lines,
            size: (0, false),
            sizes,
            runs,
        })
    }

    fn show_properties(&mut self, ui: &mut Ui, it: &mut Properties) {
        it.size = it.sizes.try_iter().last().unwrap_or(it.size);
        let title = match &it.files[..] {
            [file] => file.name.clone(),
            files => words::count(files.len(), "file", "files"),
        };
        ui.horizontal(|ui| {
            if let [file] = &it.files[..] {
                let (rect, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                self.picture(ui, file, rect, 1.0);
            }
            heading(ui, &title);
        });
        ui.add_space(6.0);
        let (size, counted) = it.size;
        let more = if counted { "" } else { "…" };
        let size = ("Size", format!("{}{more}", words::size(size)));
        let muted = theme::palette(ui.visuals()).muted;
        let grid = Grid::new("properties").num_columns(2);
        let grid = grid.spacing(vec2(20.0, 6.0)).min_row_height(22.0);
        grid.show(ui, |ui| {
            for (name, text) in it.lines.iter().chain([&size]) {
                ui.colored_label(muted, *name);
                ui.add(Label::new(text).truncate());
                ui.end_row();
            }
            let (Some(runs), [file]) = (&mut it.runs, &it.files[..]) else {
                return;
            };
            ui.colored_label(muted, "Can be run");
            if switch(ui, runs).changed() {
                let host = self.linux().content(&file.path);
                let mode = self.linux().mode(&host);
                let mode = if *runs { mode | 0o111 } else { mode & !0o111 };
                if self.linux().own(&host, mode).is_ok() {
                    let letters = mode_in_letters(mode);
                    it.lines
                        .iter_mut()
                        .filter(|it| it.0 == "Permissions")
                        .for_each(|it| it.1 = letters.clone());
                }
            }
        });
    }
}

/// Such as `rw-r--r--`.
fn mode_in_letters(mode: u32) -> String {
    let letters = "rwxrwxrwx".chars().enumerate();
    let letters = letters.map(|(at, it)| if mode >> (8 - at) & 1 == 1 { it } else { '-' });
    letters.collect()
}

pub fn heading(ui: &mut Ui, text: &str) {
    let color = theme::palette(ui.visuals()).text;
    let width = ui.available_width();
    let mut job = egui::text::LayoutJob::simple(text.into(), theme::bold_font(), color, width);
    job.wrap.max_rows = 2;
    ui.add(Label::new(job).wrap());
}

/// How large the dialog around `confirm` is.
pub const QUESTION: (f32, f32) = (280.0, 156.0);

/// Whether to do it, once there is an answer. With an empty `yes` that can't be said. `focused`: it
/// gets the keys.
pub fn confirm(ui: &mut Ui, text: &str, yes: &str, focused: bool) -> Option<bool> {
    let clicked = question(ui, text, |ui| {
        let yes = !yes.is_empty() && primary_button(ui, yes).clicked();
        let cancel = ui.button("Cancel").clicked();
        (yes || cancel).then_some(yes)
    });
    let key = |key| focused && !Popup::is_any_open(ui.ctx()) && ui.input(|it| it.key_pressed(key));
    clicked
        .or(key(Key::Enter).then_some(true))
        .or(key(Key::Escape).then_some(false))
}

/// In the middle, with the answers below each other, the most important one first.
fn question<R>(ui: &mut Ui, text: &str, answers: impl FnOnce(&mut Ui) -> R) -> R {
    let layout = Layout::top_down_justified(Align::Center);
    let room = vec2(ui.available_width(), 40.0);
    ui.allocate_ui_with_layout(room, Layout::top_down(Align::Center), |ui| {
        ui.set_min_height(room.y);
        heading(ui, text);
    });
    ui.spacing_mut().item_spacing.y = 8.0;
    ui.with_layout(layout, answers).inner
}

/// At the bottom right of a dialog, the most important one last.
pub fn buttons<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> Option<R>) -> Option<R> {
    let all = ui.max_rect();
    let mut ui = part(ui, "answers", all.with_min_y(all.bottom() - 32.0));
    ui.with_layout(Layout::right_to_left(Align::Center), content)
        .inner
}

fn open_with(
    ui: &mut Ui,
    file: &Path,
    apps: &[Arc<Entry>],
    able: usize,
    always: &mut bool,
) -> Option<Arc<Entry>> {
    heading(ui, &format!("Open “{}” with", jobs::name(file)));
    ui.add_space(4.0);
    let mut chosen = None;
    let area = ScrollArea::vertical().auto_shrink(false);
    area.max_height(ui.available_height() - 80.0)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (index, app) in apps.iter().enumerate() {
                if index == able && index > 0 {
                    ui.separator();
                }
                let size = vec2(ui.available_width(), 40.0);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                let palette = theme::palette(ui.visuals());
                ground(ui, &response, rect, palette.text, false);
                let at = pos2(rect.left() + 24.0, rect.center().y);
                let place = Rect::from_center_size(at, vec2(28.0, 28.0));
                pictures::paint(ui.painter(), &[&app.icon], &app.name, place);
                let room = rect
                    .with_min_x(rect.left() + 48.0)
                    .with_max_x(rect.right() - 12.0);
                let (align, font) = (Align2::LEFT_CENTER, theme::font());
                text(ui, room, align, &app.name, font, palette.text);
                if response.clicked() {
                    chosen = Some(app.clone());
                }
            }
            if apps.is_empty() {
                ui.label(
                    RichText::new("There are no apps").color(theme::palette(ui.visuals()).muted),
                );
            }
        });
    if !apps.is_empty() {
        ui.checkbox(always, "Always for this type");
    }
    chosen
}
