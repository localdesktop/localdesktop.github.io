//! What is in a folder, kept up to date on a thread of its own.

use std::{
    fs, io,
    mem::MaybeUninit,
    os::fd::OwnedFd,
    path::{Path, PathBuf},
    sync::{
        mpsc::{channel, Receiver, Sender, TryRecvError},
        Arc,
    },
    thread,
    time::{Duration, UNIX_EPOCH},
};

use egui::Context;
use rustix::{
    fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags},
    io::Errno,
};

use super::{
    linux::{is_hidden, Linux},
    network::{self, is_open, Item, Network, Problem},
    types::{symbol, Types},
    words::seconds,
};
use crate::android::{desktop::entries::Entry, proot::account::hard_link};

/// Waiting this long for a folder is not felt, but an empty window in between is seen.
const PATIENCE: Duration = Duration::from_millis(60);
/// Changes come in bursts.
const CALM: Duration = Duration::from_millis(100);
/// Reading sizes and dates of more files than this takes a while, so names come first.
const MANY: usize = 1000;
const MAX_FOUND: usize = 500;

#[derive(Clone)]
pub struct File {
    pub path: PathBuf,
    /// What to show. It has a path in front when it was found further down.
    pub name: String,
    /// For sorting: in lower case, and with numbers that compare by their value.
    pub key: String,
    pub is_folder: bool,
    pub is_link: bool,
    pub symbol: &'static str,
    pub size: u64,
    /// Seconds since 1970, or 0 if that isn't known.
    pub modified: i64,
    /// What it starts: see `Entries::of_file`.
    pub app: Option<Arc<Entry>>,
}

impl File {
    /// What people call it.
    pub fn title(&self) -> &str {
        self.app.as_ref().map_or(&self.name, |it| &it.name)
    }

    pub fn is_dotfile(&self) -> bool {
        self.path
            .file_name()
            .is_some_and(|it| it.to_string_lossy().starts_with('.'))
    }
}

pub type Listing = Result<Vec<File>, &'static str>;

/// What it takes to read files.
#[derive(Clone)]
pub struct Tools {
    pub linux: Arc<Linux>,
    pub types: Arc<Types>,
    pub ctx: Context,
}

impl Tools {
    /// Nothing without a user in Linux, who has the files.
    pub fn new(ctx: &Context) -> Option<Self> {
        let linux = Arc::new(Linux::new()?);
        Some(Self {
            types: Arc::new(Types::load(&linux)),
            linux,
            ctx: ctx.clone(),
        })
    }

    fn list(&self, folder: &Path, details: bool) -> Listing {
        if network::server(folder).is_some() {
            return self.list_far(folder, &Network::new(self, || true));
        }
        const CLOSED: &str = "You can't open this folder";
        let explain = |error: io::Error| match error.kind() {
            io::ErrorKind::NotFound => "This folder doesn't exist",
            io::ErrorKind::NotADirectory => "This isn't a folder",
            _ => CLOSED,
        };
        let real = self.linux.real(folder);
        if !self.linux.may_list(&real) {
            return Err(CLOSED);
        }
        let host = self.linux.host_of(&real);
        let mut files: Vec<_> = fs::read_dir(&host)
            .map_err(explain)?
            .flatten()
            .filter_map(|it| {
                let path = folder.join(it.file_name());
                self.file(path, it.path(), it.file_type().ok()?, details)
            })
            .collect();
        // PRoot shows these even if there is no folder to put them on.
        for shared in &self.linux.shared {
            if shared.parent() == Some(&real)
                && !files.iter().any(|it| it.path.ends_with("Android"))
            {
                let host = self.linux.host_of(shared);
                let kind = fs::metadata(&host).ok().map(|it| it.file_type());
                files.extend(kind.and_then(|it| self.file(shared.clone(), host, it, details)));
            }
        }
        Ok(files)
    }

    fn list_far(&self, folder: &Path, network: &Network) -> Listing {
        let items = network.list(folder, false).map_err(Problem::text)?;
        // What a server calls a file must not lead out of its folder.
        let is_name = |it: &Item| Path::new(&it.name).file_name() == Some(it.name.as_ref());
        let items = items.into_iter().filter(is_name);
        let files = items.map(|it| File {
            size: it.size.max(0) as u64,
            modified: seconds(&it.mod_time),
            ..self.named(folder.join(&it.name), it.is_dir)
        });
        Ok(files.collect())
    }

    /// What is known without a look at it.
    pub fn named(&self, path: PathBuf, is_folder: bool) -> File {
        let name = path.file_name().map(|it| it.to_string_lossy().into_owned());
        let name = name.unwrap_or("Linux".into());
        File {
            symbol: match is_folder {
                true => self.folder_symbol(&path),
                false => symbol(&name, self.types.by_name(&name)),
            },
            key: sort_key(&name),
            name,
            is_folder,
            is_link: false,
            size: 0,
            modified: 0,
            app: None,
            path,
        }
    }

    pub fn describe(&self, path: &Path) -> Option<File> {
        let host = self.linux.host(path);
        let kind = fs::symlink_metadata(&host).ok()?.file_type();
        self.file(path.to_owned(), host, kind, true)
    }

    /// `host` is the file itself, even if it is a symlink.
    fn file(
        &self,
        path: PathBuf,
        mut host: PathBuf,
        kind: fs::FileType,
        details: bool,
    ) -> Option<File> {
        if is_hidden(&path.file_name().unwrap_or_default().to_string_lossy()) {
            return None;
        }
        let mut is_folder = kind.is_dir();
        let mut is_link = kind.is_symlink();
        if is_link {
            is_link = hard_link(&host).is_none();
            host = self.linux.content(&path);
            is_folder = host.is_dir();
        }
        let about = details.then(|| fs::metadata(&host).ok()).flatten();
        let modified = about
            .as_ref()
            .and_then(|it| it.modified().ok()?.duration_since(UNIX_EPOCH).ok());
        Some(File {
            is_link,
            size: about.map_or(0, |it| it.len()),
            modified: modified.map_or(0, |it| it.as_secs() as i64),
            ..self.named(path, is_folder)
        })
    }

    /// The folders everyone has look a little different.
    pub fn folder_symbol(&self, path: &Path) -> &'static str {
        if self.linux.shared.iter().any(|it| it == path) {
            return "phone";
        }
        let known = PLACES
            .iter()
            .find(|(name, _)| path == self.linux.home.join(name));
        known.map_or("", |(_, symbol)| symbol)
    }
}

/// In the user's home.
pub const PLACES: [(&str, &str); 6] = [
    ("Desktop", "display"),
    ("Documents", "text"),
    ("Downloads", "download"),
    ("Music", "music"),
    ("Pictures", "picture"),
    ("Videos", "video"),
];

pub fn sort_key(name: &str) -> String {
    let mut key = String::new();
    let mut number = String::new();
    for letter in name.chars().flat_map(char::to_lowercase).chain(['\0']) {
        if letter.is_ascii_digit() {
            number.push(letter);
            continue;
        }
        if !number.is_empty() {
            key += &format!("{:0>20}", number.trim_start_matches('0'));
            number.clear();
        }
        key.push(letter);
    }
    key
}

/// Reads a folder again whenever something in it changes, until it is dropped.
pub struct Folder {
    listings: Receiver<Listing>,
    listing: Option<Listing>,
    watch: Option<(Arc<OwnedFd>, i32)>,
    /// Tells the thread of a folder on a server when this is dropped.
    _open: Option<Sender<()>>,
}

impl Folder {
    /// `names_first`: before the sizes and dates, if there are many.
    pub fn open(path: &Path, tools: &Tools, names_first: bool) -> Self {
        if network::server(path).is_some() {
            return Self::open_far(path.to_owned(), tools.clone());
        }
        let host = tools.linux.content(path);
        if path == tools.linux.trash() {
            let _ = tools.linux.create_folders(&host);
        }
        let watch = || -> io::Result<_> {
            let inotify = inotify::init(CreateFlags::CLOEXEC)?;
            let changes = WatchFlags::CREATE
                | WatchFlags::DELETE
                | WatchFlags::MOVE
                | WatchFlags::CLOSE_WRITE
                | WatchFlags::ATTRIB
                | WatchFlags::DELETE_SELF
                | WatchFlags::MOVE_SELF
                | WatchFlags::ONLYDIR;
            let id = inotify::add_watch(&inotify, &host, changes)?;
            Ok((Arc::new(inotify), id))
        };
        let watch = watch().ok();
        let (sender, listings) = channel();
        let (path, tools, inotify) = (path.to_owned(), tools.clone(), watch.clone());
        let inotify = inotify.map(|(it, _)| it);
        thread::spawn(move || keep_reading(&path, &tools, inotify, sender, names_first));
        let listing = listings.recv_timeout(PATIENCE).ok();
        Self {
            listings,
            listing,
            watch,
            _open: None,
        }
    }

    /// Servers don't tell what changes: it is read once, and its server stays connected.
    fn open_far(path: PathBuf, tools: Tools) -> Self {
        let ((sender, listings), (open, closed)) = (channel(), channel());
        thread::spawn(move || {
            let network = Network::new(&tools, || is_open(&closed));
            let _ = sender.send(tools.list_far(&path, &network));
            tools.ctx.request_repaint();
            let _ = closed.recv();
            network.linger();
        });
        Self {
            listings,
            listing: None,
            watch: None,
            _open: Some(open),
        }
    }

    /// If it changed since the last call.
    pub fn news(&mut self) -> Option<Listing> {
        self.listings.try_iter().last().or(self.listing.take())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // Its thread gets to know that as an event.
        if let Some((inotify, id)) = &self.watch {
            let _ = inotify::remove_watch(inotify, *id);
        }
    }
}

fn keep_reading(
    path: &Path,
    tools: &Tools,
    watch: Option<Arc<OwnedFd>>,
    sender: Sender<Listing>,
    names_first: bool,
) {
    let mut watching = watch.is_some();
    let send = |listing| {
        let heard = sender.send(listing).is_ok();
        tools.ctx.request_repaint();
        heard
    };
    let names = names_first.then(|| tools.list(path, false));
    let names = names.filter(|it| it.as_ref().is_ok_and(|it| it.len() > MANY));
    if names.is_some_and(|it| !send(it)) {
        return;
    }
    while send(tools.list(path, true)) && watching {
        watching = watch.as_deref().is_some_and(wait_for_change);
        thread::sleep(CALM);
        // Nobody looks at it anymore.
        if watch.as_ref().is_some_and(|it| Arc::strong_count(it) == 1) {
            return;
        }
    }
}

/// Returns false if there won't be any more: the folder is gone, or nobody looks at it anymore.
fn wait_for_change(inotify: &OwnedFd) -> bool {
    let mut buffer = [MaybeUninit::<u8>::uninit(); 4096];
    let mut events = inotify::Reader::new(inotify, &mut buffer);
    loop {
        let flags = events.next().map(|event| event.events());
        match flags {
            Ok(flags) if flags.contains(ReadFlags::IGNORED) => return false,
            Ok(_) if events.is_buffer_empty() => return true,
            Ok(_) | Err(Errno::INTR) => {}
            Err(_) => return false,
        }
    }
}

/// Looks through all folders in a folder, until it is dropped.
pub struct Search {
    pub found: Vec<File>,
    pub done: bool,
    news: Receiver<Vec<File>>,
}

impl Search {
    /// `words` in lower case. `all`: also what is in the folder itself.
    pub fn start(folder: &Path, words: String, dotfiles: bool, all: bool, tools: &Tools) -> Self {
        let (sender, news) = channel();
        let (folder, tools) = (folder.to_owned(), tools.clone());
        thread::spawn(move || {
            search(&folder, &words, dotfiles, all, &tools, &sender);
            drop(sender);
            tools.ctx.request_repaint();
        });
        Self {
            found: Vec::new(),
            done: false,
            news,
        }
    }

    /// Returns whether there is more.
    pub fn update(&mut self) -> bool {
        let before = self.found.len();
        self.done = loop {
            match self.news.try_recv() {
                Ok(new) => self.found.extend(new),
                Err(error) => break error == TryRecvError::Disconnected,
            }
        };
        self.found.len() != before
    }
}

fn search(
    folder: &Path,
    words: &str,
    dotfiles: bool,
    all: bool,
    tools: &Tools,
    sender: &Sender<Vec<File>>,
) {
    let mut folders = vec![folder.to_owned()];
    let (mut next, mut last) = (Vec::new(), Vec::new());
    let mut count = 0;
    while !folders.is_empty() && count < MAX_FOUND {
        for inner in folders.drain(..) {
            let mut found = Vec::new();
            for file in tools.list(&inner, false).unwrap_or_default() {
                if file.is_dotfile() && !dotfiles {
                    continue;
                }
                let fits = (all || inner != folder) && file.name.to_lowercase().contains(words);
                if fits && count < MAX_FOUND {
                    let about = match network::server(folder) {
                        Some(_) => Some(file.clone()),
                        None => tools.describe(&file.path),
                    };
                    if let Some(mut it) = about {
                        let path = file.path.strip_prefix(folder).unwrap_or(&file.path);
                        it.name = path.to_string_lossy().into_owned();
                        found.push(it);
                        count += 1;
                    }
                }
                // Folders of the system have no files of their own.
                let system = ["/proc", "/sys", "/dev"]
                    .iter()
                    .any(|it| file.path.starts_with(it));
                if file.is_folder && !file.is_link && !system {
                    // Android takes longer to read its own.
                    let is_shared = tools.linux.shared.contains(&file.path);
                    let folders = if is_shared { &mut last } else { &mut next };
                    folders.push(file.path);
                }
            }
            let is_new = !found.is_empty();
            // Even without any, to notice when nobody waits for them anymore.
            if sender.send(found).is_err() {
                return;
            }
            if is_new {
                tools.ctx.request_repaint();
            }
        }
        // Those further down come later.
        folders.append(&mut next);
        if folders.is_empty() {
            folders.append(&mut last);
        }
    }
}
