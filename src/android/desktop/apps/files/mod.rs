//! Browses the files of the Linux system.

mod bars;
mod dialogs;
mod folder;
mod jobs;
mod linux;
mod thumbnails;
mod types;
mod view;
pub mod words;

use std::{
    collections::{HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use egui::{Context, Id, Key, Modifiers, Pos2, Rect, Ui, UiBuilder};
use serde::{Deserialize, Serialize};

pub use self::jobs::{Job, News};
use self::{
    dialogs::Dialog,
    folder::{File, Folder, Listing, Search, Tools},
    jobs::{Answer, Task},
    linux::Linux,
    thumbnails::Thumbnails,
};
use super::{App, OurApp};
use crate::android::{
    desktop::{
        entries::Entry,
        menus::{menu, Item, Menu},
        server::{Dragged, Received},
        session::quote,
        shell::{layout::Chrome, Action, Shared},
    },
    proot::account::hard_link,
    utils::ndk::call_java,
};

/// How long a message stays, in seconds.
const NOTICE: f64 = 8.0;
/// An interactive shell ends with the code of what ran last in it, which would keep the window.
const SHELL: &str = "\"$SHELL\"; true";

/// How the user wants to see folders.
#[derive(Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct View {
    pub list: bool,
    pub hidden_files: bool,
    pub sort: Sort,
    pub backwards: bool,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub enum Sort {
    #[default]
    Name,
    Size,
    Modified,
}

/// What menus and keys do, mostly to the selected files.
#[derive(Clone, Copy, PartialEq)]
enum Command {
    Open,
    OpenWith,
    Run,
    Cut,
    Copy,
    Paste,
    CopyPath,
    Rename,
    Trash,
    Delete,
    Restore,
    Empty,
    NewFolder,
    NewFile,
    Compress,
    Extract,
    Terminal,
    Share,
    Properties,
    SelectAll,
    HiddenFiles,
    Search,
    TypePath,
    Back,
    Forward,
    Up,
}

impl Command {
    /// Its symbol, its name and the keys that do the same.
    fn look(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Open => ("open", "Open", "Enter"),
            Self::OpenWith => ("grid", "Open with", ""),
            Self::Run => ("play", "Run", ""),
            Self::Cut => ("cut", "Cut", "Ctrl+X"),
            Self::Copy => ("copy", "Copy", "Ctrl+C"),
            Self::Paste => ("paste", "Paste", "Ctrl+V"),
            Self::CopyPath => ("text", "Copy path", ""),
            Self::Rename => ("rename", "Rename", "F2"),
            Self::Trash => ("trash", "Move to trash", "Delete"),
            Self::Delete => ("trash", "Delete forever", "Delete"),
            Self::Restore => ("back", "Restore", ""),
            Self::Empty => ("trash", "Empty trash", ""),
            Self::NewFolder => ("folder", "New folder", "Ctrl+Shift+N"),
            Self::NewFile => ("file", "New file", ""),
            Self::Compress => ("archive", "Compress", ""),
            Self::Extract => ("folder", "Extract", ""),
            Self::Terminal => ("terminal", "Open in terminal", ""),
            Self::Share => ("share", "Share", ""),
            Self::Properties => ("info", "Properties", "Alt+Enter"),
            Self::SelectAll => ("", "Select all", "Ctrl+A"),
            Self::HiddenFiles => ("", "Hidden files", "Ctrl+H"),
            Self::Search => ("search", "Search", "Ctrl+F"),
            Self::TypePath => ("", "Go to folder", "Ctrl+L"),
            Self::Back => ("back", "Back", "Alt+Left"),
            Self::Forward => ("forward", "Forward", "Alt+Right"),
            Self::Up => ("up", "Up", "Alt+Up"),
        }
    }
}

/// Files that were cut or copied, in any window.
#[derive(Clone)]
struct Clip {
    files: Vec<PathBuf>,
    cut: bool,
}

struct Renaming {
    path: PathBuf,
    name: String,
    /// The text field still has to get the focus.
    fresh: bool,
}

pub struct Browser {
    tools: Tools,
    /// The open folder.
    place: PathBuf,
    back: Vec<PathBuf>,
    ahead: Vec<PathBuf>,
    folder: Folder,
    listing: Listing,
    view: View,
    /// The folder can be changed.
    writable: bool,
    search: Option<String>,
    deeper: Option<Search>,
    typed_path: Option<String>,
    /// Sorted, and without those that shouldn't be seen.
    shown: Vec<File>,
    stale: bool,
    selected: HashSet<PathBuf>,
    /// Where the arrow keys go on from.
    cursor: Option<PathBuf>,
    /// The other end of what Shift selects.
    anchor: Option<PathBuf>,
    /// To select as soon as they are there.
    awaited: Vec<PathBuf>,
    /// Scroll to the cursor.
    reveal: bool,
    /// How many files are next to and above each other.
    grid: (usize, usize),
    /// Taps select instead of open, after a long press.
    picking: bool,
    renaming: Option<Renaming>,
    /// Where the rubber band starts, relative to the first file.
    band: Option<Pos2>,
    /// A finger rests on a file, and drags it once it moves.
    held: bool,
    /// Over this window, and the folder there that takes it.
    dragged: Option<Dragged>,
    drop: Option<PathBuf>,
    dialog: Option<Dialog>,
    sidebar: bool,
    job: Option<Job>,
    tasks: VecDeque<Task>,
    /// A message, and until when it stays.
    notice: Option<(String, f64)>,
    thumbnails: Thumbnails,
    /// To do once everything is drawn, or there would be an empty picture in between.
    asked: Vec<Command>,
    next: Option<PathBuf>,
}

impl Browser {
    /// In a folder, or in that of a file, which gets selected.
    pub fn new(ctx: &Context, start: Option<PathBuf>) -> Option<Self> {
        let tools = Tools::new(ctx)?;
        let linux = tools.linux.clone();
        let start = start.unwrap_or_else(|| linux.home.clone());
        let is_folder = linux.content(&start).is_dir();
        let place = start
            .parent()
            .filter(|_| !is_folder)
            .unwrap_or(&start)
            .to_owned();
        Some(Self {
            folder: Folder::open(&place, &tools),
            listing: Ok(Vec::new()),
            view: View::default(),
            writable: linux.may_change(&place),
            tools,
            back: Vec::new(),
            ahead: Vec::new(),
            search: None,
            deeper: None,
            typed_path: None,
            shown: Vec::new(),
            stale: true,
            selected: HashSet::new(),
            cursor: None,
            anchor: None,
            awaited: (!is_folder).then_some(start).into_iter().collect(),
            place,
            reveal: false,
            grid: (1, 1),
            picking: false,
            renaming: None,
            band: None,
            held: false,
            dragged: None,
            drop: None,
            dialog: None,
            sidebar: false,
            job: None,
            tasks: VecDeque::new(),
            notice: None,
            thumbnails: Thumbnails::default(),
            asked: Vec::new(),
            next: None,
        })
    }

    fn linux(&self) -> &Linux {
        &self.tools.linux
    }

    fn in_trash(&self) -> bool {
        self.place == self.linux().trash()
    }

    /// What people call a folder.
    fn name_of(&self, path: &Path) -> String {
        let linux = self.linux();
        if path == linux.home {
            "Home".into()
        } else if path == linux.trash() {
            "Trash".into()
        } else if linux.shared.iter().any(|it| it == path) {
            "Android".into()
        } else {
            let name = path.file_name().map(|it| it.to_string_lossy().into_owned());
            name.unwrap_or("Linux".into())
        }
    }

    /// Take in what threads found out.
    fn update(&mut self, ui: &Ui, shared: &Shared) {
        if let Some(listing) = self.folder.news() {
            self.listing = listing;
            self.stale = true;
        }
        self.stale |= self.deeper.as_mut().is_some_and(|it| it.update());
        let news: Vec<_> = self.job.iter().flat_map(|it| it.news.try_iter()).collect();
        for news in news {
            match news {
                News::Conflict(name, several) => {
                    self.dialog = Some(Dialog::Conflict(name, several.then_some(false)));
                }
                News::Done(made, error) => {
                    self.job = None;
                    if made.iter().any(|it| it.parent() == Some(&self.place)) {
                        // It could hide them.
                        self.stop_search();
                    }
                    self.awaited = made;
                    self.refresh();
                    if let Some(error) = error {
                        self.tell(ui, error);
                    }
                }
            }
        }
        if self.job.is_none() {
            let task = self.tasks.pop_front();
            self.job = task.map(|it| Job::start(it, &self.tools));
        }
        if self.job.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        if self.view != shared.settings.files {
            self.view = shared.settings.files.clone();
            self.stale = true;
        }
    }

    fn tell(&mut self, ui: &Ui, text: impl Into<String>) {
        let now = ui.input(|it| it.time);
        self.notice = Some((text.into(), now + NOTICE));
        ui.ctx().request_repaint();
    }

    /// Find out what to show, and in which order.
    fn arrange(&mut self) {
        if !std::mem::take(&mut self.stale) {
            return;
        }
        let view = &self.view;
        let words = self.search.as_deref().unwrap_or_default().to_lowercase();
        let files = self.listing.as_deref().unwrap_or_default().iter();
        let files = files.filter(|it| view.hidden_files || !it.is_dotfile());
        let files = files.filter(|it| it.name.to_lowercase().contains(&words));
        self.shown = files.cloned().collect();
        self.shown.sort_by(|a, b| {
            let order = match view.sort {
                Sort::Name => a.key.cmp(&b.key),
                Sort::Size => b.size.cmp(&a.size).then_with(|| a.key.cmp(&b.key)),
                Sort::Modified => b.modified.cmp(&a.modified).then_with(|| a.key.cmp(&b.key)),
            };
            let order = if view.backwards {
                order.reverse()
            } else {
                order
            };
            b.is_folder.cmp(&a.is_folder).then(order)
        });
        let deeper = self.deeper.iter().flat_map(|it| &it.found);
        self.shown.extend(deeper.cloned());

        let there: HashSet<_> = self.shown.iter().map(|it| &it.path).collect();
        let awaited = self.awaited.iter().filter(|it| there.contains(it));
        let awaited: HashSet<_> = awaited.cloned().collect();
        self.selected.retain(|it| there.contains(it));
        if !awaited.is_empty() {
            self.awaited.clear();
            self.cursor = self
                .shown
                .iter()
                .map(|it| &it.path)
                .find(|it| awaited.contains(*it))
                .cloned();
            self.anchor = self.cursor.clone();
            self.selected = awaited;
            self.reveal = true;
        } else if !words.is_empty() && self.selected.is_empty() {
            // So that Enter opens it.
            self.cursor = self.shown.first().map(|it| it.path.clone());
            self.selected.extend(self.cursor.clone());
        }
        self.picking &= !self.selected.is_empty();
    }

    /// Don't wait until the change is noticed.
    fn refresh(&mut self) {
        self.folder = Folder::open(&self.place, &self.tools);
        if let Some(listing) = self.folder.news() {
            self.listing = listing;
        }
        self.stale = true;
    }

    fn show_folder(&mut self, path: PathBuf) {
        self.writable = self.linux().may_change(&path);
        if path == self.linux().trash() {
            let host = self.linux().content(&path);
            let _ = self.linux().create_folders(&host);
        }
        self.place = path;
        self.listing = Ok(Vec::new());
        self.stop_search();
        self.typed_path = None;
        self.renaming = None;
        self.sidebar = false;
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.awaited.clear();
        // From the top again.
        self.reveal = true;
        self.shown.clear();
        self.refresh();
    }

    fn go(&mut self, path: PathBuf) {
        self.stop_search();
        if path != self.place {
            self.back.push(self.place.clone());
            self.ahead.clear();
            self.show_folder(path);
        }
        self.sidebar = false;
    }

    /// Through the folders seen before.
    fn go_back(&mut self, back: bool) {
        let from = if back {
            &mut self.back
        } else {
            &mut self.ahead
        };
        if let Some(path) = from.pop() {
            let to = if back {
                &mut self.ahead
            } else {
                &mut self.back
            };
            to.push(self.place.clone());
            let last = self.place.clone();
            self.show_folder(path);
            self.awaited.push(last);
        }
    }

    fn go_up(&mut self) {
        let above = self.place.parent().map(Path::to_owned);
        if let Some(above) = above.filter(|_| !self.in_trash()) {
            let last = self.place.clone();
            self.go(above);
            self.awaited.push(last);
        }
    }

    /// Show what has these words in its name. Without any, everything is there again.
    fn search_for(&mut self, words: String) {
        self.deeper = (!words.is_empty()).then(|| {
            Search::start(
                &self.place,
                words.to_lowercase(),
                self.view.hidden_files,
                &self.tools,
            )
        });
        self.search = Some(words);
        self.selected.clear();
        self.reveal = true;
        self.stale = true;
    }

    fn stop_search(&mut self) {
        self.search = None;
        self.deeper = None;
        self.reveal = true;
        self.stale = true;
    }

    /// The selected files, in the order they are shown.
    fn selection(&self) -> Vec<File> {
        let selected = self
            .shown
            .iter()
            .filter(|it| self.selected.contains(&it.path));
        selected.cloned().collect()
    }

    /// Its place among the files that are shown.
    fn index_of(&self, path: &Option<PathBuf>) -> Option<usize> {
        let path = path.as_ref()?;
        self.shown.iter().position(|it| it.path == *path)
    }

    fn select_only(&mut self, path: &Path) {
        self.selected = HashSet::from([path.to_owned()]);
        self.cursor = Some(path.to_owned());
        self.anchor = self.cursor.clone();
    }

    /// Everything between the last one that was chosen alone and this one.
    fn select_to(&mut self, path: &Path) {
        let place = Some(path.to_owned());
        let (from, to) = (self.index_of(&self.anchor), self.index_of(&place));
        let (Some(from), Some(to)) = (from, to) else {
            return self.select_only(path);
        };
        let range = from.min(to)..=from.max(to);
        self.selected = self.shown[range].iter().map(|it| it.path.clone()).collect();
        self.cursor = place;
    }

    fn may_change(&self, files: &[File]) -> bool {
        // Those a search found can be anywhere.
        files.iter().all(|it| self.linux().may_move(&it.path))
    }

    /// Paste and drop.
    fn bring(&mut self, clip: Clip, folder: PathBuf) {
        self.tasks.push_back(match clip.cut {
            true if folder == self.linux().trash() => Task::Trash(clip.files),
            true => Task::Move(clip.files, folder),
            false => Task::Copy(clip.files, folder),
        });
    }

    fn act(&mut self, command: Command, ui: &Ui, shared: &mut Shared) {
        let files = self.selection();
        let paths: Vec<_> = files.iter().map(|it| it.path.clone()).collect();
        let changeable = !files.is_empty() && self.may_change(&files);
        let clip = Id::unique("files to paste");
        if matches!(command, Command::Open | Command::OpenWith) {
            // Perhaps an app for it was installed just now.
            shared.entries.refresh(ui.ctx());
        }
        match command {
            Command::Open => match &files[..] {
                [folder] if folder.is_folder => self.go(folder.path.clone()),
                files => {
                    for file in files.iter().filter(|it| !it.is_folder) {
                        self.open(file, shared);
                    }
                }
            },
            Command::OpenWith => {
                if let [file] = &files[..] {
                    self.dialog = Some(self.open_with(file, shared));
                }
            }
            Command::Run => {
                if let [file] = &files[..] {
                    let folder = quote(file.path.parent().unwrap_or(&self.place));
                    let path = quote(&file.path);
                    shared.actions.push(if is_app_image(&file.name) {
                        // Without FUSE, which doesn't work in PRoot.
                        Action::Run(format!(
                            "cd {folder} && chmod u+x {path}; APPIMAGE_EXTRACT_AND_RUN=1 {path}"
                        ))
                    } else {
                        let command = format!("cd {folder} && {path}; {SHELL}");
                        Action::Open(OurApp::Terminal(Some(command)))
                    });
                }
            }
            Command::Cut | Command::Copy => {
                let cut = command == Command::Cut;
                if !files.is_empty() && (changeable || !cut) {
                    ui.data_mut(|it| it.insert_temp(clip, Clip { files: paths, cut }));
                }
            }
            Command::Paste => {
                let files: Option<Clip> = ui.data(|it| it.get_temp(clip));
                if let Some(files) = files.filter(|_| self.writable) {
                    if files.cut {
                        ui.data_mut(|it| it.remove::<Clip>(clip));
                    }
                    self.bring(files, self.place.clone());
                }
            }
            Command::CopyPath => {
                let paths = if paths.is_empty() {
                    vec![self.place.clone()]
                } else {
                    paths
                };
                let paths: Vec<_> = paths.iter().map(|it| it.to_string_lossy()).collect();
                ui.ctx().copy_text(paths.join("\n"));
            }
            Command::Rename if !self.in_trash() => {
                if let ([file], true) = (&files[..], changeable) {
                    self.rename(&file.path);
                }
            }
            Command::Trash if self.in_trash() => return self.act(Command::Delete, ui, shared),
            Command::Trash if changeable => self.tasks.push_back(Task::Trash(paths)),
            Command::Delete if changeable => self.dialog = Some(Dialog::Delete(paths)),
            Command::Restore => self.tasks.push_back(Task::Restore(paths)),
            Command::Empty => {
                let all = self.listing.as_deref().unwrap_or_default();
                let all: Vec<_> = all.iter().map(|it| it.path.clone()).collect();
                self.dialog = (!all.is_empty()).then_some(Dialog::Delete(all));
            }
            Command::NewFolder | Command::NewFile if self.writable => {
                self.create(command == Command::NewFolder, ui);
            }
            Command::Compress if changeable => {
                let name = match &files[..] {
                    [one] if one.is_folder => &one.name,
                    [one] => jobs::split_name(&one.name).0,
                    _ => "Archive",
                };
                let archive = self.place.join(format!("{name}.zip"));
                // Without `./`, names that start with `@` or `-C` mean something else.
                let names = files.iter().map(|it| quote(&Path::new(".").join(&it.name)));
                let names: Vec<_> = names.collect();
                let command = format!(
                    "cd {} && bsdtar -s ',^\\./,,' -acf \"$made\" {}",
                    quote(&self.place),
                    names.join(" ")
                );
                self.tasks.push_back(Task::Compress(command, archive));
            }
            Command::Extract if self.writable => {
                for file in files.iter().filter(|it| types::is_archive(&it.name)) {
                    let name = jobs::split_name(&file.name).0;
                    let path = quote(&file.path);
                    let command = match types::is_single(&file.name) {
                        true => format!("bsdcat {path} > \"$made\""),
                        false => format!("mkdir \"$made\" && bsdtar -xf {path} -C \"$made\""),
                    };
                    let wished = self.place.join(name);
                    self.tasks.push_back(Task::Extract(command, wished));
                }
            }
            Command::Terminal => {
                let folder = match &files[..] {
                    [folder] if folder.is_folder => &folder.path,
                    _ => &self.place,
                };
                let command = format!("cd {}; {SHELL}", quote(folder));
                shared
                    .actions
                    .push(Action::Open(OurApp::Terminal(Some(command))));
            }
            Command::Share => {
                let files = for_android(&paths);
                call_java(&shared.android_app, "ClipboardProvider", "share", |env| {
                    Ok(vec![env.new_string(files)?.into()])
                });
            }
            Command::Properties => self.dialog = Some(self.properties(files)),
            Command::SelectAll => {
                self.selected = self.shown.iter().map(|it| it.path.clone()).collect();
            }
            Command::HiddenFiles => {
                let view = &mut shared.settings.files;
                view.hidden_files = !view.hidden_files;
            }
            Command::Search => self.search_for(String::new()),
            Command::TypePath => {
                self.stop_search();
                self.typed_path = Some(self.place.to_string_lossy().into_owned());
            }
            Command::Back => self.go_back(true),
            Command::Forward => self.go_back(false),
            Command::Up => self.go_up(),
            _ => {}
        }
        ui.ctx().request_repaint();
    }

    fn create(&mut self, folder: bool, ui: &Ui) {
        let name = if folder { "New folder" } else { "New file" };
        let path = self.linux().free(&self.place.join(name));
        let host = self.linux().host(&path);
        let made = match folder {
            true => self.linux().create_folder(&host, 0o755),
            false => fs::File::create_new(&host).and_then(|_| self.linux().own(&host, 0o644)),
        };
        if made.is_err() {
            return self.tell(ui, format!("{name}: it didn't work"));
        }
        self.stop_search();
        self.awaited = vec![path.clone()];
        self.refresh();
        self.rename(&path);
    }

    fn rename(&mut self, path: &Path) {
        self.renaming = Some(Renaming {
            path: path.to_owned(),
            name: jobs::name(path),
            fresh: true,
        });
        self.picking = false;
    }

    fn finish_renaming(&mut self, ui: &Ui) {
        let Some(Renaming { path, name, .. }) = self.renaming.take() else {
            return;
        };
        let unchanged = name == jobs::name(&path);
        let name = name.trim();
        if name.is_empty() || unchanged {
            return;
        }
        let new = path.with_file_name(name);
        let (from, to) = (self.linux().host(&path), self.linux().host(&new));
        let bad = name.contains('/') || name == "." || name == ".." || linux::is_hidden(name);
        // Android's storage ignores case, and renaming a file to itself does nothing.
        let same = jobs::is_same(&from, &to);
        let rename = || match same {
            true => {
                let aside = jobs::free(&to);
                jobs::rename(&from, &aside).and_then(|_| jobs::rename(&aside, &to))
            }
            false => jobs::rename(&from, &to),
        };
        let problem = if bad {
            "This name isn't possible"
        } else if jobs::exists(&to) && !same {
            "This name is taken"
        } else if rename().is_err() {
            "It didn't work"
        } else {
            self.awaited = vec![new];
            return self.refresh();
        };
        self.tell(ui, problem);
    }

    fn open(&mut self, file: &File, shared: &mut Shared) {
        match self.open_with(file, shared) {
            Dialog::OpenWith {
                apps, able: 1.., ..
            } => {
                shared.actions.push(apps[0].start(Some(&file.path)));
            }
            dialog => self.dialog = Some(dialog),
        }
    }

    fn open_with(&self, file: &File, shared: &Shared) -> Dialog {
        let mime = self.tools.types.of(self.linux(), &file.path);
        let mut apps = self.tools.types.apps(self.linux(), &shared.entries, &mime);
        let able = apps.len();
        let others = shared
            .entries
            .all()
            .iter()
            .filter(|it| it.command.is_some());
        let others: Vec<Arc<Entry>> = others
            .filter(|it| !apps.iter().any(|app| app.command == it.command))
            .cloned()
            .collect();
        apps.extend(others);
        Dialog::OpenWith {
            file: file.path.clone(),
            apps,
            able,
        }
    }

    fn keys(&mut self, ui: &mut Ui, shared: &mut Shared) {
        const NONE: Modifiers = Modifiers::NONE;
        const CTRL: Modifiers = Modifiers::COMMAND;
        const SHIFT: Modifiers = Modifiers::SHIFT;
        const ALT: Modifiers = Modifiers::ALT;
        const ALWAYS: [(Modifiers, Key, Command); 7] = [
            (CTRL, Key::F, Command::Search),
            (CTRL, Key::L, Command::TypePath),
            (CTRL, Key::H, Command::HiddenFiles),
            (CTRL.plus(SHIFT), Key::N, Command::NewFolder),
            (ALT, Key::ArrowLeft, Command::Back),
            (ALT, Key::ArrowRight, Command::Forward),
            (ALT, Key::ArrowUp, Command::Up),
        ];
        const WHILE_NOT_TYPING: [(Modifiers, Key, Command); 10] = [
            (CTRL, Key::A, Command::SelectAll),
            (CTRL, Key::X, Command::Cut),
            (CTRL, Key::C, Command::Copy),
            (CTRL, Key::V, Command::Paste),
            (ALT, Key::Enter, Command::Properties),
            (NONE, Key::Enter, Command::Open),
            (NONE, Key::Backspace, Command::Up),
            (NONE, Key::F2, Command::Rename),
            (SHIFT, Key::Delete, Command::Delete),
            (NONE, Key::Delete, Command::Trash),
        ];
        let typing = ui.ctx().egui_wants_keyboard_input();
        let mut pressed = Vec::new();
        ui.input_mut(|input| {
            let mut find = |keys: &[(Modifiers, Key, Command)]| {
                let keys = keys
                    .iter()
                    .filter(|(modifiers, key, _)| input.consume_key(*modifiers, *key));
                pressed.extend(keys.map(|(.., command)| *command));
            };
            find(&ALWAYS);
            if !typing {
                find(&WHILE_NOT_TYPING);
            }
            for (button, command) in [
                (egui::PointerButton::Extra1, Command::Back),
                (egui::PointerButton::Extra2, Command::Forward),
            ] {
                if input.pointer.button_clicked(button) {
                    pressed.push(command);
                }
            }
        });
        for command in pressed {
            self.act(command, ui, shared);
        }
        let searching = self.search.is_some() && self.renaming.is_none();
        if !typing || searching {
            self.move_cursor(ui, typing);
        }
        if typing {
            return;
        }
        if ui.input_mut(|it| it.consume_key(NONE, Key::Escape)) {
            if self.search.is_some() {
                self.stop_search();
            } else {
                self.selected.clear();
                self.picking = false;
            }
        }
        let text: String = ui.input(|it| {
            let text = it.events.iter().filter_map(|it| match it {
                egui::Event::Text(text) => Some(text.as_str()),
                _ => None,
            });
            text.collect()
        });
        if !text.trim().is_empty() {
            self.search_for(text);
        }
    }

    /// With the arrow keys and such.
    fn move_cursor(&mut self, ui: &Ui, typing: bool) {
        let (columns, rows) = self.grid;
        let count = self.shown.len();
        let now = self.index_of(&self.cursor);
        let now = now.filter(|_| !self.selected.is_empty());
        let step = |key| match key {
            Key::ArrowDown => Some(columns as isize),
            Key::ArrowUp => Some(-(columns as isize)),
            Key::PageDown => Some((columns * rows) as isize),
            Key::PageUp => Some(-((columns * rows) as isize)),
            _ if typing => None,
            Key::ArrowRight if columns > 1 => Some(1),
            Key::ArrowLeft if columns > 1 => Some(-1),
            Key::Home => Some(-(count as isize)),
            Key::End => Some(count as isize),
            _ => None,
        };
        let mut moved = None;
        ui.input_mut(|input| {
            input.events.retain(|event| {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                else {
                    return true;
                };
                let step = step(*key).filter(|_| !modifiers.alt && !modifiers.ctrl);
                let Some(step) = step else { return true };
                moved = Some((step, modifiers.shift));
                false
            });
        });
        let Some((step, extend)) = moved.filter(|_| count > 0) else {
            return;
        };
        let last = count as isize - 1;
        let next = match now {
            Some(now) => (now as isize + step).clamp(0, last) as usize,
            None if step == count as isize => last as usize,
            None => 0,
        };
        let path = self.shown[next].path.clone();
        match extend {
            true => self.select_to(&path),
            false => self.select_only(&path),
        }
        self.reveal = true;
    }
}

impl App for Browser {
    fn ui(&mut self, ui: &mut Ui, shared: &mut Shared, chrome: Chrome) {
        self.update(ui, shared);
        let idle = self.dialog.is_none() && !egui::Popup::is_any_open(ui.ctx());
        if chrome.focused && idle {
            self.keys(ui, shared);
        }
        self.arrange();

        let narrow = Chrome::is_narrow(ui);
        self.drop = None;
        let takes = chrome.dragged && self.dialog.is_none();
        self.dragged = shared.drag.take_if(|_| takes);
        let mut middle = Chrome::content(ui);
        let folders = self.folders();
        if self.has_footer(ui) {
            let footer = middle.with_min_y(middle.bottom() - bars::FOOTER);
            middle.max.y = footer.top();
            self.footer(&mut part(ui, "footer", footer));
        } else if folders.len() > 1 && !narrow {
            let path = middle.with_min_y(middle.bottom() - bars::PATH);
            middle.max.y = path.top();
            self.path(&mut part(ui, "path", path), folders);
        }
        let scrolled = self.files(&mut part(ui, "files", middle), shared, narrow);
        let mut toolbar = chrome.toolbar(ui, scrolled, &mut self.sidebar);
        self.toolbar(&mut toolbar, shared, narrow);
        if let Some(mut side) = chrome.sidebar(ui, &mut self.sidebar) {
            self.side(&mut side);
        }
        self.take();
        if takes {
            shared.drag = self.dragged.take();
        }
        self.dialog(ui, shared, chrome);
        self.thumbnails.update(&self.tools);
        for command in std::mem::take(&mut self.asked) {
            self.act(command, ui, shared);
        }
        if let Some(path) = self.next.take() {
            self.go(path);
            ui.ctx().request_repaint();
        }
    }

    fn title(&self) -> String {
        self.name_of(&self.place)
    }

    fn menus(&self, shared: &Shared) -> Vec<Menu> {
        use Command::*;
        let menu = |title, groups: &[&[Command]]| {
            let look = |it: &Command| {
                let (_, name, keys) = it.look();
                (name, keys)
            };
            let groups = groups.iter().map(|it| it.iter().map(look).collect());
            let groups: Vec<Vec<_>> = groups.collect();
            menu(title, &groups.join(&("", "")))
        };
        let mut view = menu("View", &[&[HiddenFiles]]);
        if let Some(Item::Command(it)) = view.items.first_mut() {
            it.checked = shared.settings.files.hidden_files;
        }
        vec![
            menu("File", &[&[NewFolder], &[Open, Rename, Trash, Properties]]),
            menu("Edit", &[&[Cut, Copy, Paste], &[SelectAll, Search]]),
            view,
            menu("Go", &[&[Back, Forward, Up], &[TypePath]]),
        ]
    }
}

/// A part of the window with its own content.
fn part(ui: &mut Ui, name: &str, rect: Rect) -> Ui {
    let mut part = ui.new_child(UiBuilder::new().id_salt(name).max_rect(rect));
    part.shrink_clip_rect(rect);
    part
}

/// Copy files from Android to where people look for new ones.
pub fn receive(ctx: &Context, files: Received) -> Option<Job> {
    let tools = Tools::new(ctx)?;
    let folder = tools.linux.home.join("Downloads");
    let _ = tools.linux.create_folders(&tools.linux.content(&folder));
    let job = Job::start(Task::Receive(files, folder), &tools);
    // It needn't ask.
    let _ = job.answers.send((Answer::KeepBoth, true));
    Some(job)
}

/// Where Android finds these files, for `ClipboardProvider`, which can't hand out folders.
pub fn for_android(files: &[PathBuf]) -> String {
    let linux = Linux::new();
    let places = linux.iter().flat_map(|linux| {
        files.iter().map(|it| {
            // A hard link has its name only where it is.
            let host = linux.host(it);
            hard_link(&host).map_or_else(|| linux.content(it), |_| host)
        })
    });
    let files = places.filter(|it| it.is_file());
    let files: Vec<_> = files.map(|it| it.to_string_lossy().into_owned()).collect();
    files.join("\0")
}

/// For the shell.
pub fn is_app_image(name: &str) -> bool {
    name.to_lowercase().ends_with(".appimage")
}
