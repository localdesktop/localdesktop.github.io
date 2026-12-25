//! Browses the files of the Linux system.

mod bars;
mod borrowed;
mod connect;
mod desktop;
mod dialogs;
mod documents;
mod folder;
mod jobs;
mod linux;
mod network;
mod tab;
mod thumbnails;
mod types;
mod view;
pub mod words;

use std::{
    collections::VecDeque,
    fs, iter,
    path::{Path, PathBuf},
    sync::{
        mpsc::{channel, Receiver, Sender},
        Arc,
    },
    time::{Duration, Instant},
};

use egui::{Context, Id, Key, Modifiers, Pos2, Rect, Ui, UiBuilder};
use serde::{Deserialize, Serialize};

pub use self::{
    borrowed::keep_unsent,
    desktop::{choose, desktop_folder, has_icon, offers, show_on_desktop},
    dialogs::{confirm, QUESTION},
    folder::{File, Search, Tools, PLACES},
    jobs::{name, Job, News},
    linux::Linux,
};
use self::{
    connect::Connect,
    dialogs::Dialog,
    jobs::{Answer, Change, Origin, Task},
    network::Problem,
    tab::{Gate, Renaming, Tab},
    thumbnails::Thumbnails,
};
use super::{App, OurApp, SHELL};
use crate::android::{
    bridges::{self, Bridge},
    desktop::{
        entries::Entry,
        menus::{menu, Item, Menu},
        server::{Content, Dragged, Received, Selection},
        session::quote,
        shell::{
            layout::Chrome,
            widgets::{TabWish, TABS},
            Action, Shared,
        },
    },
    printing::print,
    proot::account::hard_link,
    utils::ndk::call_java,
};

/// How long a message stays, in seconds.
const NOTICE: f64 = 8.0;

/// How the user wants to see folders.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub list: bool,
    pub hidden_files: bool,
    pub sort: Sort,
    pub backwards: bool,
    /// The folders in the sidebar, as paths from the user's home.
    pub favorites: Vec<String>,
}

impl Default for View {
    fn default() -> Self {
        let places = PLACES.map(|(name, _)| name.into());
        Self {
            list: false,
            hidden_files: false,
            sort: Sort::default(),
            backwards: false,
            favorites: iter::once(String::new()).chain(places).collect(),
        }
    }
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
    OpenInTab,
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
    Print,
    Share,
    Keep,
    ShowOnDesktop,
    OpenInAndroid,
    SaveToAndroid,
    FromAndroid,
    Properties,
    SelectAll,
    HiddenFiles,
    Refresh,
    Search,
    TypePath,
    Back,
    Forward,
    Up,
    NewTab,
    CloseTab,
    NextTab,
    PreviousTab,
    Undo,
    Redo,
}

impl Command {
    /// These need a file that Linux or Android can see, which one on a server isn't.
    const NEAR: [Self; 11] = [
        Self::Run,
        Self::NewFile,
        Self::Compress,
        Self::Extract,
        Self::Terminal,
        Self::Print,
        Self::Share,
        Self::Keep,
        Self::ShowOnDesktop,
        Self::OpenInAndroid,
        Self::SaveToAndroid,
    ];

    /// Its symbol, its name and the keys that do the same.
    fn look(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Open => ("open", "Open", "Enter"),
            Self::OpenInTab => ("plus", "Open in new tab", ""),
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
            Self::Print => ("print", "Print", ""),
            Self::Share => ("share", "Share", ""),
            Self::Keep => ("sidebar", "Add to sidebar", ""),
            Self::ShowOnDesktop => ("display", "Show on the desktop", ""),
            Self::OpenInAndroid => ("phone", "Open in Android", ""),
            Self::SaveToAndroid => ("up", "Save to Android app", ""),
            Self::FromAndroid => ("phone", "From Android apps", ""),
            Self::Properties => ("info", "Properties", "Alt+Enter"),
            Self::SelectAll => ("", "Select all", "Ctrl+A"),
            Self::HiddenFiles => ("", "Hidden files", "Ctrl+H"),
            Self::Refresh => ("", "Refresh", "F5"),
            Self::Search => ("search", "Search", "Ctrl+F"),
            Self::TypePath => ("", "Go to folder", "Ctrl+L"),
            Self::Back => ("back", "Back", "Alt+Left"),
            Self::Forward => ("forward", "Forward", "Alt+Right"),
            Self::Up => ("up", "Up", "Alt+Up"),
            Self::NewTab => ("plus", "New tab", "Ctrl+T"),
            Self::CloseTab => ("close", "Close tab", "Ctrl+W"),
            Self::NextTab => ("forward", "Next tab", "Ctrl+Tab"),
            Self::PreviousTab => ("back", "Previous tab", "Ctrl+Shift+Tab"),
            Self::Undo => ("", "Undo", "Ctrl+Z"),
            Self::Redo => ("", "Redo", "Ctrl+Shift+Z"),
        }
    }

    /// The icons on the desktop have no bars and tabs, and stay in their folder.
    fn needs_window(self) -> bool {
        use Command::*;
        matches!(
            self,
            OpenInTab
                | HiddenFiles
                | Search
                | TypePath
                | Back
                | Forward
                | Up
                | NewTab
                | CloseTab
                | NextTab
                | PreviousTab
        )
    }
}

type Pasted = (Arc<Content>, PathBuf);

/// What happened to files, in any window, the last change at the end.
#[derive(Clone, Default)]
struct History {
    done: Vec<Change>,
    undone: Vec<Change>,
}

pub struct Browser {
    tools: Tools,
    /// It is the icons on the desktop, not a window.
    is_desktop: bool,
    /// The folder whose files are there, whoever this is.
    on_desktop: Option<PathBuf>,

    tabs: Vec<Tab>,
    active: usize,
    view: View,
    /// When the apps were read that the tabs know.
    apps: Option<Instant>,
    /// How many files further the one at the right, the one below and the next page are.
    grid: [usize; 3],
    /// Where the rubber band starts, relative to the first file.
    band: Option<Pos2>,
    /// A finger rests on a file, and drags it once it moves.
    held: bool,
    /// The start of a name that is typed on the desktop, and when its last letter came.
    typed: (String, f64),
    /// Over this window, and the folder there that takes it.
    dragged: Option<Dragged>,
    drop: Option<PathBuf>,
    dialog: Option<Dialog>,
    sidebar: bool,
    /// The line of the sidebar that is dragged to another place.
    moved: Option<PathBuf>,
    job: Option<Job>,
    tasks: VecDeque<Task>,
    /// `Undo` or `Redo`, if that is what happens now.
    turn: Option<Command>,
    /// See `Shared`.
    copied: Option<Selection>,
    /// To paste into these folders, once whoever has it handed it over.
    pasted: (Sender<Pasted>, Receiver<Pasted>),
    /// A message, and until when it stays.
    notice: Option<(String, f64)>,
    thumbnails: Thumbnails,
    /// To do once everything is drawn, or there would be an empty picture in between.
    asked: Vec<Command>,
    next: Option<PathBuf>,
    done: bool,
}

impl Browser {
    /// In a folder, or in that of a file, which gets selected.
    pub fn new(ctx: &Context, start: Option<PathBuf>) -> Option<Self> {
        let tools = Tools::new(ctx)?;
        let start = start.unwrap_or_else(|| tools.linux.home.clone());
        Some(Self::with(Tab::open(start, &tools), tools))
    }

    fn with(tab: Tab, tools: Tools) -> Self {
        Self {
            tabs: vec![tab],
            active: 0,
            tools,
            is_desktop: false,
            on_desktop: None,
            view: View::default(),
            apps: None,
            grid: [0, 1, 1],
            band: None,
            held: false,
            typed: Default::default(),
            dragged: None,
            drop: None,
            dialog: None,
            sidebar: false,
            moved: None,
            job: None,
            tasks: VecDeque::new(),
            turn: None,
            copied: None,
            pasted: channel(),
            notice: None,
            thumbnails: Thumbnails::default(),
            asked: Vec::new(),
            next: None,
            done: false,
        }
    }

    fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    /// Behind the others.
    fn open_tab(&mut self, place: PathBuf) {
        self.tabs.push(Tab::open(place, &self.tools));
        self.sidebar = false;
    }

    /// Close a tab, or the window with the last one.
    fn close_tab(&mut self, index: usize) {
        if self.tabs.len() == 1 {
            self.done = true;
            return;
        }
        self.tabs.remove(index);
        if self.active > index || self.active == self.tabs.len() {
            self.active -= 1;
        }
    }

    fn linux(&self) -> &Linux {
        &self.tools.linux
    }

    /// In a folder on a server.
    fn is_far(&self) -> bool {
        network::server(&self.tab().place).is_some()
    }

    fn in_trash(&self) -> bool {
        self.tab().place == self.linux().trash()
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

    fn open_gate(&self, shared: &mut Shared) {
        match self.tab().gate {
            Some(Gate::Connect) => bridges::connect(&shared.android_app, Bridge::Files, None),
            Some(Gate::Restart) => shared.actions.push(Action::Restart),
            None => {}
        }
    }

    /// Take in what threads found out.
    fn update(&mut self, ui: &Ui, shared: &mut Shared) {
        self.copied = shared.copied.clone();
        let pasted: Vec<_> = self.pasted.1.try_iter().collect();
        for (content, folder) in pasted {
            if !content.files.is_empty() {
                self.bring(content.files.clone(), content.cut, folder);
                if content.cut {
                    shared.actions.push(Action::Copy(None));
                }
            } else if let Some(picture) = &content.picture {
                let mime_type = picture.mime_type.clone();
                let name = mime_type.replace("image/", "Picture.");
                let file = Selection::Ours(content).open(mime_type);
                let files: Vec<_> = file.into_iter().map(|it| (name.clone(), it)).collect();
                let files = Received::new(files.into());
                self.tasks.push_back(Task::Receive(files, folder));
            }
        }
        for tab in &mut self.tabs {
            tab.update(&self.tools);
            if !self.is_desktop && self.tools.linux.is_unplugged(&tab.place) {
                tab.go(self.tools.linux.home.clone(), &self.tools);
            }
        }
        let tab = &mut self.tabs[self.active];
        if tab.listing.as_ref().err() == Some(&Problem::Login.text()) && self.dialog.is_none() {
            // The password was changed.
            tab.listing = Err("Not connected");
            let mut servers = network::servers(&self.tools.linux).into_iter();
            let address = servers.find(|(it, _)| Some(&**it) == network::server(&tab.place));
            let address = address.map(|(_, it)| it).filter(|it| !it.is_empty());
            self.dialog = address.map(|it| Dialog::Connect(Connect::again(it)));
        }
        let news: Vec<_> = self.job.iter().flat_map(|it| it.news.try_iter()).collect();
        for news in news {
            match news {
                News::Conflict(name, several) => {
                    self.dialog = Some(Dialog::Conflict(name, several.then_some(false)));
                }
                News::Change(change) => {
                    let turn = self.turn.take();
                    self.remember(change, turn);
                }
                News::Name(folder) => {
                    if folder.parent() == Some(&self.tab().place) {
                        self.rename(&folder);
                    }
                }
                News::Open(file, app) => shared.actions.push(app.start(Some(&file))),
                News::Done(made, error) => {
                    self.job = None;
                    if self.turn.take().is_some() {
                        // The next ones built on it.
                        self.history(|it| it.undone.clear());
                    }
                    for tab in &mut self.tabs {
                        if made.iter().any(|it| it.parent() == Some(&tab.place)) {
                            // It could hide them.
                            tab.stop_search();
                            tab.awaited = made.clone();
                        }
                    }
                    for (index, tab) in self.tabs.iter_mut().enumerate() {
                        // Nothing else tells what changed on a server.
                        if index == self.active || network::server(&tab.place).is_some() {
                            tab.refresh(&self.tools);
                        }
                    }
                    if let Some(error) = error {
                        self.tell(ui, error);
                    }
                }
            }
        }
        if self.job.is_none() {
            let task = self.tasks.pop_front();
            if matches!(task, Some(Task::Delete(_))) {
                // Undo could take away the last copy of one.
                self.history(std::mem::take);
            }
            self.job = task.map(|it| Job::start(it, &self.tools));
        }
        let asks = matches!(self.dialog, Some(Dialog::Conflict(..)));
        if self.job.is_some() && !asks {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        let settings = &shared.settings;
        let mut view = settings.files.clone();
        if self.is_desktop {
            (view.list, view.hidden_files) = (false, false);
            (view.sort, view.backwards) = (settings.desktop_sort, false);
        }
        let home = &self.tools.linux.home;
        self.on_desktop = settings.desktop.as_ref().map(|it| home.join(it));
        let apps = Some(shared.entries.loaded);
        if (&self.view, self.apps) != (&view, apps) {
            (self.view, self.apps) = (view, apps);
            self.tabs.iter_mut().for_each(|it| it.stale = true);
        }
    }

    fn history<R>(&self, run: impl FnOnce(&mut History) -> R) -> R {
        let id = Id::unique("what happened to files");
        let ctx = &self.tools.ctx;
        ctx.data_mut(|it| run(it.get_temp_mut_or_default(id)))
    }

    /// `turn` is `Undo` or `Redo` if this only goes back or forth.
    fn remember(&self, change: Change, turn: Option<Command>) {
        self.history(|it| match turn {
            Some(Command::Undo) => it.undone.push(change),
            Some(_) => it.done.push(change),
            None => {
                it.undone.clear();
                it.done.push(change);
            }
        });
    }

    fn is_busy(&self) -> bool {
        self.job.is_some() || !self.tasks.is_empty()
    }

    fn tell(&mut self, ui: &Ui, text: impl Into<String>) {
        let now = ui.input(|it| it.time);
        self.notice = Some((text.into(), now + NOTICE));
        ui.ctx().request_repaint();
    }

    fn may_change(&self, files: &[File]) -> bool {
        // Those a search found can be anywhere.
        files.iter().all(|it| self.linux().may_move(&it.path))
    }

    /// Paste and drop.
    fn bring(&mut self, files: Vec<PathBuf>, cut: bool, folder: PathBuf) {
        self.tasks.push_back(match cut {
            true if folder == self.linux().trash() => Task::Trash(files),
            true => Task::Move(files, folder),
            false => Task::Copy(files, folder),
        });
    }

    fn act(&mut self, command: Command, ui: &Ui, shared: &mut Shared) {
        if self.is_desktop && command.needs_window() {
            return;
        }
        self.finish_renaming(ui);
        let files = self.tab().selection();
        let paths: Vec<_> = files.iter().map(|it| it.path.clone()).collect();
        let changeable = !files.is_empty() && self.may_change(&files);
        let (in_trash, busy) = (self.in_trash(), self.is_busy());
        let far = self.is_far();
        if matches!(command, Command::Open | Command::OpenWith) {
            // Perhaps an app for it was installed just now.
            shared.entries.refresh(ui.ctx());
        }
        let count = self.tabs.len();
        let tab = &mut self.tabs[self.active];
        match command {
            Command::Open if tab.gate.is_some() => self.open_gate(shared),
            Command::Open => match &files[..] {
                [folder] if folder.is_folder && self.is_desktop => {
                    let open = OurApp::Files(Some(folder.path.clone()));
                    shared.actions.push(Action::Open(open));
                }
                [folder] if folder.is_folder => tab.go(folder.path.clone(), &self.tools),
                files => {
                    for file in files.iter().filter(|it| !it.is_folder) {
                        self.open(file, shared);
                    }
                }
            },
            Command::OpenInTab => {
                if let [folder] = &files[..] {
                    self.open_tab(folder.path.clone());
                }
            }
            Command::OpenWith => {
                if let [file] = &files[..] {
                    self.dialog = Some(self.open_with(file, shared));
                }
            }
            Command::Run => {
                if let [file] = &files[..] {
                    let folder = quote(file.path.parent().unwrap_or(&tab.place));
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
                    let files = Content {
                        cut,
                        ..paths[..].into()
                    };
                    shared.actions.push(Action::Copy(Some(files.into())));
                }
            }
            Command::Paste => {
                if let Some(copied) = self.copied.as_ref().filter(|_| tab.writable) {
                    let (sender, folder) = (self.pasted.0.clone(), tab.place.clone());
                    let ctx = ui.ctx().clone();
                    copied.content(move |it| {
                        let _ = sender.send((it, folder));
                        ctx.request_repaint();
                    });
                }
            }
            Command::CopyPath => {
                let paths = if paths.is_empty() {
                    vec![tab.place.clone()]
                } else {
                    paths
                };
                let paths: Vec<_> = paths.iter().map(|it| it.to_string_lossy()).collect();
                ui.ctx().copy_text(paths.join("\n"));
            }
            Command::Rename if !in_trash => {
                // That of an app says which one it is.
                let fixed = files.iter().any(|it| it.app.is_some());
                if let ([file], true) = (&files[..], changeable && !fixed) {
                    self.rename(&file.path);
                }
            }
            Command::Trash if in_trash || far => return self.act(Command::Delete, ui, shared),
            Command::Trash if changeable => self.tasks.push_back(Task::Trash(paths)),
            Command::Delete if changeable => self.dialog = Some(Dialog::Delete(paths)),
            Command::Restore => self.tasks.push_back(Task::Restore(paths)),
            Command::Empty => {
                let all = tab.listing.as_deref().unwrap_or_default();
                let all: Vec<_> = all.iter().map(|it| it.path.clone()).collect();
                self.dialog = (!all.is_empty()).then_some(Dialog::Delete(all));
            }
            Command::NewFolder | Command::NewFile if tab.writable => {
                self.create(command == Command::NewFolder, ui);
            }
            Command::Compress if changeable => {
                let name = match &files[..] {
                    [one] if one.is_folder => &one.name,
                    [one] => jobs::split_name(&one.name).0,
                    _ => "Archive",
                };
                let archive = tab.place.join(format!("{name}.zip"));
                // Without `./`, names that start with `@` or `-C` mean something else.
                let names = files.iter().map(|it| quote(&Path::new(".").join(&it.name)));
                let names: Vec<_> = names.collect();
                let command = format!(
                    "cd {} && bsdtar -s ',^\\./,,' -acf \"$made\" {}",
                    quote(&tab.place),
                    names.join(" ")
                );
                self.tasks.push_back(Task::Compress(command, archive));
            }
            Command::Extract if tab.writable => {
                for file in files.iter().filter(|it| types::is_archive(&it.name)) {
                    let name = jobs::split_name(&file.name).0;
                    let path = quote(&file.path);
                    let command = match types::is_single(&file.name) {
                        true => format!("bsdcat {path} > \"$made\""),
                        false => format!("mkdir \"$made\" && bsdtar -xf {path} -C \"$made\""),
                    };
                    let wished = tab.place.join(name);
                    self.tasks.push_back(Task::Extract(command, wished));
                }
            }
            Command::Terminal => {
                let folder = match &files[..] {
                    [folder] if folder.is_folder => &folder.path,
                    _ => &tab.place,
                };
                let terminal = OurApp::terminal_in(folder);
                shared.actions.push(Action::Open(terminal));
            }
            Command::Print => {
                for file in &files {
                    match fs::File::open(self.linux().content(&file.path)) {
                        Ok(pdf) => print(&shared.android_app, pdf, file.name.clone()),
                        Err(_) => self.tell(ui, format!("{}: it didn't work", file.name)),
                    }
                }
            }
            Command::Share | Command::OpenInAndroid => {
                let files = for_android(&paths);
                let method = match command {
                    Command::Share => "share",
                    _ => "openFile",
                };
                call_java(&shared.android_app, "ClipboardProvider", method, |env| {
                    Ok(vec![env.new_string(files)?.into()])
                });
            }
            Command::Keep => {
                if let [folder] = &files[..] {
                    let home = &self.tools.linux.home;
                    shared.settings.files.keep(home, &folder.path);
                }
            }
            Command::ShowOnDesktop => {
                if let [folder] = &paths[..] {
                    let shows = self.on_desktop.as_ref() == Some(folder);
                    let folder = Some(folder.as_path()).filter(|_| !shows);
                    shared.actions.push(choose(self.linux(), folder));
                }
            }
            Command::SaveToAndroid => {
                if let [file] = &paths[..] {
                    let to = Received::default();
                    call_java(&shared.android_app, "BridgeActivity", "create", |env| {
                        let name = env.new_string(jobs::name(file))?;
                        Ok(vec![(Arc::into_raw(to.clone()) as i64).into(), name.into()])
                    });
                    self.tasks.push_back(Task::Save(file.clone(), to));
                }
            }
            Command::FromAndroid if tab.writable => {
                let files = Received::default();
                call_java(&shared.android_app, "BridgeActivity", "pick", |_| {
                    Ok(vec![(Arc::into_raw(files.clone()) as i64).into()])
                });
                let folder = tab.place.clone();
                self.tasks.push_back(Task::Receive(files, folder));
            }
            Command::Properties => self.dialog = Some(self.properties(files)),
            Command::SelectAll => {
                tab.selected = tab.shown.iter().map(|it| it.path.clone()).collect();
            }
            Command::HiddenFiles => {
                let view = &mut shared.settings.files;
                view.hidden_files = !view.hidden_files;
            }
            Command::Refresh => tab.refresh(&self.tools),
            Command::Search => {
                tab.search_for(String::new(), self.view.hidden_files, &self.tools);
            }
            Command::TypePath => {
                tab.stop_search();
                tab.typed_path = Some(tab.place.to_string_lossy().into_owned());
            }
            Command::Back => tab.go_back(true, &self.tools),
            Command::Forward => tab.go_back(false, &self.tools),
            Command::Up => tab.go_up(&self.tools),
            Command::NewTab => {
                let place = tab.place.clone();
                self.open_tab(place);
                self.active = count;
            }
            Command::CloseTab => self.close_tab(self.active),
            Command::NextTab => self.active = (self.active + 1) % count,
            Command::PreviousTab => self.active = (self.active + count - 1) % count,
            Command::Undo | Command::Redo if !busy => {
                let change = self.history(|it| match command {
                    Command::Undo => it.done.pop(),
                    _ => it.undone.pop(),
                });
                if let Some(change) = change {
                    self.turn = Some(command);
                    self.tasks.push_back(Task::Undo(change));
                }
            }
            _ => {}
        }
        self.sidebar = false;
        ui.ctx().request_repaint();
    }

    fn create(&mut self, folder: bool, ui: &Ui) {
        let (title, name) = match folder {
            true => ("New folder", "new folder"),
            false => ("New file", "new file"),
        };
        if self.is_far() {
            let wished = self.tab().place.join(title);
            return self.tasks.push_back(Task::NewFolder(wished));
        }
        let path = self.linux().free(&self.tab().place.join(title));
        let host = self.linux().host(&path);
        if self.linux().create(&host, folder).is_err() {
            return self.tell(ui, format!("{title}: it didn't work"));
        }
        self.made(&path, name);
        self.rename(&path);
    }

    /// Select a new file. `name`: see `Change`.
    fn made(&mut self, path: &Path, name: &'static str) {
        let print = Some(jobs::print(&self.linux().host(path)));
        let files = vec![(path.to_owned(), Origin::New(print))];
        self.remember(Change { name, files }, None);
        let tab = &mut self.tabs[self.active];
        tab.stop_search();
        tab.awaited = vec![path.to_owned()];
        tab.refresh(&self.tools);
    }

    fn rename(&mut self, path: &Path) {
        let tab = &mut self.tabs[self.active];
        tab.renaming = Some(Renaming {
            path: path.to_owned(),
            name: jobs::name(path),
            fresh: true,
        });
        tab.picking = false;
    }

    fn finish_renaming(&mut self, ui: &Ui) {
        let tab = &mut self.tabs[self.active];
        let Some(Renaming { path, name, .. }) = tab.renaming.take() else {
            return;
        };
        let unchanged = name == jobs::name(&path);
        let name = name.trim();
        if name.is_empty() || unchanged {
            return;
        }
        let new = path.with_file_name(name);
        let linux = &self.tools.linux;
        let (from, to) = (linux.host(&path), linux.host(&new));
        let bad = name.contains('/') || name == "." || name == ".." || linux::is_hidden(name);
        let problem = if bad {
            "This name isn't possible"
        } else if network::server(&path).is_some() {
            return self.tasks.push_back(Task::Rename(path, name.into()));
        } else if jobs::is_taken(&to, &from) {
            "This name is taken"
        } else if jobs::rename(&from, &to).is_err() {
            "It didn't work"
        } else {
            tab.awaited = vec![new.clone()];
            tab.refresh(&self.tools);
            let files = vec![(new, Origin::Moved(path))];
            let name = "rename";
            return self.remember(Change { name, files }, None);
        };
        self.tell(ui, problem);
    }

    fn open(&mut self, file: &File, shared: &mut Shared) {
        if let Some(app) = shared.entries.of_file(&file.path) {
            return shared.actions.push(app.start(None));
        }
        match self.open_with(file, shared) {
            Dialog::OpenWith {
                apps, able: 1.., ..
            } => {
                self.start(&apps[0], &file.path, shared);
            }
            dialog => self.dialog = Some(dialog),
        }
    }

    fn start(&mut self, app: &Arc<Entry>, file: &Path, shared: &mut Shared) {
        match network::server(file) {
            Some(_) => self.tasks.push_back(Task::Open(file.into(), app.clone())),
            None => shared.actions.push(app.start(Some(file))),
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
            mime,
            apps,
            able,
            always: false,
        }
    }

    fn keys(&mut self, ui: &mut Ui, shared: &mut Shared) {
        const NONE: Modifiers = Modifiers::NONE;
        const CTRL: Modifiers = Modifiers::COMMAND;
        const SHIFT: Modifiers = Modifiers::SHIFT;
        const ALT: Modifiers = Modifiers::ALT;
        const ALWAYS: [(Modifiers, Key, Command); 11] = [
            (CTRL, Key::F, Command::Search),
            (CTRL, Key::L, Command::TypePath),
            (CTRL, Key::H, Command::HiddenFiles),
            (CTRL.plus(SHIFT), Key::N, Command::NewFolder),
            (ALT, Key::ArrowLeft, Command::Back),
            (ALT, Key::ArrowRight, Command::Forward),
            (ALT, Key::ArrowUp, Command::Up),
            (CTRL, Key::T, Command::NewTab),
            (CTRL, Key::W, Command::CloseTab),
            (CTRL.plus(SHIFT), Key::Tab, Command::PreviousTab),
            (CTRL, Key::Tab, Command::NextTab),
        ];
        const WHILE_NOT_TYPING: [(Modifiers, Key, Command); 13] = [
            (CTRL, Key::A, Command::SelectAll),
            (CTRL, Key::X, Command::Cut),
            (CTRL, Key::C, Command::Copy),
            (CTRL, Key::V, Command::Paste),
            (CTRL.plus(SHIFT), Key::Z, Command::Redo),
            (CTRL, Key::Z, Command::Undo),
            (ALT, Key::Enter, Command::Properties),
            (NONE, Key::Enter, Command::Open),
            (NONE, Key::Backspace, Command::Up),
            (NONE, Key::F2, Command::Rename),
            (NONE, Key::F5, Command::Refresh),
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
        let tab = &mut self.tabs[self.active];
        let searching = tab.search.is_some() && tab.renaming.is_none();
        if !typing || searching {
            tab.move_cursor(ui, self.grid, typing);
        }
        if typing {
            return;
        }
        if tab.renaming.is_none() && ui.input_mut(|it| it.consume_key(NONE, Key::Escape)) {
            if tab.search.is_some() {
                tab.stop_search();
            } else {
                tab.selected.clear();
                tab.picking = false;
            }
        }
        let text: String = ui.input(|it| {
            let text = it.events.iter().filter_map(|it| match it {
                egui::Event::Text(text) => Some(text.as_str()),
                _ => None,
            });
            text.collect()
        });
        if self.is_desktop && !text.is_empty() {
            self.select_by_name(ui, &text);
        } else if !text.trim().is_empty() {
            tab.search_for(text, self.view.hidden_files, &self.tools);
        }
    }
}

impl App for Browser {
    fn ui(&mut self, ui: &mut Ui, shared: &mut Shared, chrome: Chrome) {
        self.update(ui, shared);
        let idle = self.dialog.is_none() && !egui::Popup::is_any_open(ui.ctx());
        if chrome.focused && idle {
            self.keys(ui, shared);
        }
        self.tabs[self.active].arrange(&self.view, &shared.entries, None);

        let narrow = Chrome::is_narrow(ui);
        self.drop = None;
        let takes = chrome.dragged && self.dialog.is_none();
        // What an open sidebar covers doesn't take any.
        self.dragged = shared.drag.take_if(|_| takes && !self.sidebar);
        let mut middle = Chrome::content(ui);
        let mut wish = None;
        let has_tabs = self.tabs.len() > 1;
        if has_tabs {
            let strip = middle.with_max_y(middle.top() + TABS);
            middle.min.y = strip.bottom();
            wish = self.strip(ui, strip);
        }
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
        let mut toolbar = chrome.toolbar(ui, scrolled && !has_tabs, &mut self.sidebar);
        self.toolbar(&mut toolbar, shared, narrow);
        if let Some(mut side) = chrome.sidebar(ui, &mut self.sidebar) {
            if self.dragged.is_none() {
                self.dragged = shared.drag.take_if(|_| takes);
            }
            self.side(&mut side, shared);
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
            self.tabs[self.active].go(path, &self.tools);
            self.sidebar = false;
            ui.ctx().request_repaint();
        }
        let Some(wish) = wish else { return };
        self.finish_renaming(ui);
        match wish {
            TabWish::Show(index) => self.active = index,
            TabWish::Close(index) => self.close_tab(index),
            TabWish::New => self.act(Command::NewTab, ui, shared),
        }
        ui.ctx().request_repaint();
    }

    fn title(&self) -> String {
        self.name_of(&self.tab().place)
    }

    fn folder(&self) -> Option<PathBuf> {
        Some(self.tab().place.clone())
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
        let mut edit = menu(
            "Edit",
            &[&[Undo, Redo], &[Cut, Copy, Paste], &[SelectAll, Search]],
        );
        let last = |it: &Vec<Change>| it.last().map(|it| it.name);
        let changes = self.history(|it| [last(&it.done), last(&it.undone)]);
        for (item, change) in edit.items.iter_mut().zip(changes) {
            if let Item::Command(it) = item {
                it.disabled = change.is_none() || self.is_busy();
                it.title = [&it.title, change.unwrap_or_default()].join(" ");
            }
        }
        vec![
            menu(
                "File",
                &[
                    &[NewFolder, NewTab],
                    &[Open, Rename, Trash, Properties],
                    &[CloseTab],
                ],
            ),
            edit,
            view,
            menu(
                "Go",
                &[&[Back, Forward, Up], &[NextTab, PreviousTab], &[TypePath]],
            ),
        ]
    }

    fn is_done(&self) -> bool {
        self.done
    }
}

/// A part of the window with its own content.
fn part(ui: &mut Ui, name: &str, rect: Rect) -> Ui {
    let mut part = ui.new_child(UiBuilder::new().id_salt(name).max_rect(rect));
    part.shrink_clip_rect(rect);
    part
}

/// Copy files from Android into a folder in the user's home.
pub fn receive(ctx: &Context, files: Received, folder: &str) -> Option<Job> {
    let tools = Tools::new(ctx)?;
    let folder = tools.linux.home.join(folder);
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
