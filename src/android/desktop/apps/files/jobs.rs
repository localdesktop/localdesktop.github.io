//! Everything that changes files, on a thread.

use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{symlink, FileTypeExt, MetadataExt},
    },
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc::{channel, Receiver, Sender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use super::{
    borrowed::borrow,
    folder::Tools,
    linux::{is_android, is_hidden, Linux},
    network::{self, unique, Network},
    words::Date,
};
use crate::android::{
    desktop::{dbus, entries::Entry, server::Received, session::quote},
    proot::{
        account::{hard_link, is_owner_record, owner_record},
        process::arch,
    },
};

/// What a file counts on top of its size, so that many small ones also make progress.
pub const FILE: u64 = 4096;
const CHUNK: usize = 1 << 20;
const INTO_ITSELF: &str = "it can't go into itself";
const FROM_NOWHERE: &str = "nobody knows where it was";
const NOT_OPEN: &str = "Android couldn't open them";
const SAME_NAMES: &str = "two names in it only differ in case";
const NO_LINKS: &str = "links can't go there";
const TAKEN: &str = "something else has its old name";
const CHANGED: &str = "it changed since then";
const REPLACED: &str = "it replaced another file";

pub enum Task {
    Copy(Vec<PathBuf>, PathBuf),
    Move(Vec<PathBuf>, PathBuf),
    Trash(Vec<PathBuf>),
    Restore(Vec<PathBuf>),
    Delete(Vec<PathBuf>),
    /// Run a command in Linux that makes `$made`: this file or folder, or one with a number if the
    /// name is taken by then.
    Compress(String, PathBuf),
    Extract(String, PathBuf),
    /// Copy files from Android into a folder.
    Receive(Received, PathBuf),
    Undo(Change),
    /// Copy a file to Android.
    Save(PathBuf, Received),
    /// These three are for servers. Give a file another name.
    Rename(PathBuf, OsString),
    NewFolder(PathBuf),
    /// Let an app have a copy of a file.
    Open(PathBuf, Arc<Entry>),
}

impl Task {
    /// What it does, and how a menu calls that.
    fn label(&self) -> (&'static str, &'static str) {
        match self {
            Self::Copy(..) | Self::Receive(..) | Self::Save(..) => ("Copying", "copy"),
            Self::Move(..) => ("Moving", "move"),
            Self::Trash(_) => ("Moving to the trash", "move to trash"),
            Self::Restore(_) => ("Restoring", "restore"),
            Self::Delete(_) => ("Deleting", "delete"),
            Self::Compress(..) => ("Compressing", "compress"),
            Self::Extract(..) => ("Extracting", "extract"),
            Self::Undo(change) => ("Undoing", change.name),
            Self::Rename(..) => ("Renaming", "rename"),
            Self::NewFolder(_) => ("Creating", "new folder"),
            Self::Open(..) => ("Opening", "open"),
        }
    }
}

/// What is needed to undo something.
#[derive(Clone)]
pub struct Change {
    /// Such as "move", for menus.
    pub name: &'static str,
    /// Where they are now.
    pub files: Vec<(PathBuf, Origin)>,
}

#[derive(Clone)]
pub enum Origin {
    /// It was there before.
    Moved(PathBuf),
    /// It is new, and this is its `print`, unless its server was gone by then.
    New(Option<u64>),
    /// It is new, and the file that had its name is gone.
    Replaced,
}

/// What to do about a file that is there already.
#[derive(Clone, Copy, PartialEq)]
pub enum Answer {
    Replace,
    KeepBoth,
    Skip,
}

pub enum News {
    /// There already is a file with this name. Others may follow.
    Conflict(String, bool),
    /// It can be undone.
    Change(Change),
    /// The user may want another name for this new folder.
    Name(PathBuf),
    /// This copy of a file is there for its app.
    Open(PathBuf, Arc<Entry>),
    /// These are new, unless something went wrong.
    Done(Vec<PathBuf>, Option<String>),
}

#[derive(Default)]
struct Progress {
    done: AtomicU64,
    /// 0 if that isn't known.
    total: AtomicU64,
    cancelled: AtomicBool,
}

pub struct Job {
    pub label: &'static str,
    pub start: Instant,
    progress: Arc<Progress>,
    pub news: Receiver<News>,
    /// The answer, and whether it is for all others too.
    pub answers: Sender<(Answer, bool)>,
}

impl Job {
    pub fn start(task: Task, tools: &Tools) -> Self {
        let progress = Arc::<Progress>::default();
        let (sender, news) = channel();
        let (answers, receiver) = channel();
        let (label, _) = task.label();
        let (tools, shown) = (tools.clone(), progress.clone());
        thread::spawn(move || {
            let goes_on = shown.clone();
            let worker = Worker {
                network: Network::new(&tools, move || !goes_on.cancelled.load(Relaxed)),
                tools,
                progress: shown,
                news: sender,
                answers: receiver,
                for_all: None,
                several: false,
                made: Vec::new(),
            };
            worker.run(task);
        });
        Self {
            label,
            start: Instant::now(),
            progress,
            news,
            answers,
        }
    }

    pub fn cancel(&self) {
        self.progress.cancelled.store(true, Relaxed);
        let _ = self.answers.send((Answer::Skip, true));
    }

    /// Wait for what it makes, but not if there is no progress for this long.
    pub fn finish(self, patience: Duration) -> Vec<PathBuf> {
        let mut last = 0;
        loop {
            match self.news.recv_timeout(patience) {
                Ok(News::Done(made, _)) => return made,
                Ok(_) => continue,
                Err(_) => {}
            }
            let done = self.progress.done.load(Relaxed);
            if std::mem::replace(&mut last, done) == done {
                self.cancel();
                return Vec::new();
            }
        }
    }

    /// From 0 to 1.
    pub fn progress(&self) -> Option<f32> {
        let total = self.progress.total.load(Relaxed);
        let done = self.progress.done.load(Relaxed);
        (total > 0).then(|| (done as f32 / total as f32).min(1.0))
    }
}

struct Worker {
    tools: Tools,
    network: Network<'static>,
    progress: Arc<Progress>,
    news: Sender<News>,
    answers: Receiver<(Answer, bool)>,
    for_all: Option<Answer>,
    several: bool,
    made: Vec<(PathBuf, Origin)>,
}

impl Worker {
    fn run(mut self, task: Task) {
        let (label, name) = task.label();
        let result = match task {
            Task::Copy(files, folder) => {
                self.expect(&files);
                self.each(files, |it, file| {
                    it.put(file, &folder, raw_name(file), false).map(drop)
                })
            }
            Task::Move(files, folder) => self.each(files, |it, file| {
                if it.put(file, &folder, raw_name(file), true)? {
                    it.forget(file);
                }
                Ok(())
            }),
            Task::Trash(files) => self.each(files, Self::trash),
            Task::Restore(files) => self.each(files, Self::restore),
            Task::Delete(files) => {
                // Servers don't tell how far they are with that.
                if !files.iter().any(|it| is_far(it)) {
                    self.expect(&files);
                }
                self.each(files, |it, file| it.delete(file))
            }
            Task::Compress(command, wished) => {
                let made = self.linux().free(&wished);
                self.each(vec![made], |it, made| {
                    let result = it.command(&command, made);
                    if result.is_err() {
                        let _ = it.remove(&it.linux().host(made), false);
                    }
                    result
                })
            }
            Task::Extract(command, wished) => {
                let made = self.linux().free(&wished);
                self.each(vec![made], |it, made| it.command(&command, made))
            }
            Task::Receive(files, folder) => {
                self.wait_for(&files);
                let files = files.get().map(Vec::as_slice);
                // Some come through a pipe, and nobody knows how much.
                let opened = files.unwrap_or_default();
                let sizes = opened.iter().map(|(_, it)| it.metadata().ok());
                let sizes = sizes.map(|it| it.filter(fs::Metadata::is_file));
                let total = sizes.map(|it| Some(it?.len() + FILE)).sum::<Option<_>>();
                // To a server they go in two steps.
                let steps = if is_far(&folder) { 2 } else { 1 };
                let total = total.unwrap_or(0) * steps;
                self.progress.total.store(total, Relaxed);
                let names = opened.iter().map(|(name, _)| name.into()).collect();
                let mut contents = opened.iter().map(|(_, it)| it);
                match files {
                    None => Ok(()),
                    Some([]) => Err(("files".into(), io::Error::other(NOT_OPEN))),
                    _ => self.each(names, |it, name| match contents.next() {
                        Some(content) => it.receive(name, content, &folder),
                        None => Ok(()),
                    }),
                }
            }
            Task::Undo(Change { mut files, .. }) => {
                // The last one first: it can be from a folder that moved after it.
                let paths = files.iter().rev().map(|(it, _)| it.clone()).collect();
                self.each(paths, |it, file| match files.pop() {
                    Some((_, origin)) => it.undo(file, origin),
                    None => Ok(()),
                })
            }
            Task::Save(file, to) => {
                self.wait_for(&to);
                match to.get().map(Vec::as_slice) {
                    None => Ok(()),
                    Some([]) => Err((self::name(&file), io::Error::other(NOT_OPEN))),
                    Some([(_, to), ..]) => {
                        self.expect(&[file.clone()]);
                        self.each(vec![file], |it, file| {
                            it.pour(&File::open(it.linux().content(file))?, to)
                        })
                    }
                }
            }
            Task::Rename(file, new) => self.each(vec![file], |it, file| {
                let folder = file.parent().unwrap_or(file);
                it.put(file, folder, new.clone(), true).map(drop)
            }),
            Task::NewFolder(wished) => self.each(vec![wished], |it, wished| {
                let made = it.free(wished)?;
                it.network.create_folder(&made)?;
                let origin = Origin::New(it.print(&made));
                it.made.push((made.clone(), origin));
                let _ = it.news.send(News::Name(made));
                Ok(())
            }),
            Task::Open(file, app) => {
                self.expect(&[file.clone()]);
                self.each(vec![file], |it, file| {
                    let copy = borrow(&it.network, file, |copy| {
                        it.whole(copy, it.copy(file, copy))
                    })?;
                    let _ = it.news.send(News::Open(copy, app.clone()));
                    Ok(())
                })
            }
        };
        let error = result.err().filter(|_| self.step(0).is_ok());
        let error = error.map(|(at, error)| {
            log::warn!("{label} {at} failed: {error}");
            let reason = match error.kind() {
                io::ErrorKind::StorageFull => "the storage is full",
                io::ErrorKind::PermissionDenied => "it isn't allowed",
                io::ErrorKind::NotFound => "it doesn't exist anymore",
                _ if error.raw_os_error().is_none() => &error.to_string(),
                _ => "it didn't work",
            };
            let start: String = at.chars().take(40).collect();
            let more = if start == at { "" } else { "…" };
            format!("{label} {start}{more}: {reason}")
        });
        // Not what a failed command left behind and `remove` took away.
        let linux = self.tools.linux.clone();
        self.made
            .retain(|(it, _)| is_far(it) || exists(&linux.host(it)));
        let made = self.made.iter().map(|(it, _)| it.clone()).collect();
        if !self.made.is_empty() {
            let files = self.made;
            let _ = self.news.send(News::Change(Change { name, files }));
        }
        let _ = self.news.send(News::Done(made, error));
        self.tools.ctx.request_repaint();
    }

    /// One that fails doesn't keep the others from working. Returns its name and why.
    fn each(
        &mut self,
        files: Vec<PathBuf>,
        mut run: impl FnMut(&mut Self, &Path) -> io::Result<()>,
    ) -> Result<(), (String, io::Error)> {
        self.several = files.len() > 1;
        let mut all = Ok(());
        for file in files {
            let result = run(self, &file);
            all = all.and(result.map_err(|error| (name(&file), error)));
            if self.step(0).is_err() {
                break;
            }
        }
        all
    }

    fn linux(&self) -> &Linux {
        &self.tools.linux
    }

    /// The app that has them may take its time, and so may the user who chooses them. If he didn't,
    /// nobody else holds this anymore.
    fn wait_for(&self, files: &Received) {
        while files.get().is_none() && Arc::strong_count(files) > 1 && self.step(0).is_ok() {
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn step(&self, by: u64) -> io::Result<()> {
        self.progress.done.fetch_add(by, Relaxed);
        match self.progress.cancelled.load(Relaxed) {
            true => Err(io::ErrorKind::Interrupted.into()),
            false => Ok(()),
        }
    }

    fn expect(&self, files: &[PathBuf]) {
        if files.iter().any(|it| is_far(it)) {
            let (size, count) = self.network.weigh(files).unwrap_or_default();
            let total = &self.progress.total;
            total.fetch_add(size + count * FILE, Relaxed);
            return;
        }
        for file in files {
            weigh(&self.linux().host(file), &mut |_, size| {
                self.progress.total.fetch_add(size + FILE, Relaxed);
                !self.progress.cancelled.load(Relaxed)
            });
        }
    }

    /// Whether this is a folder, if it is there. All of these know what to do with a server.
    fn look(&self, host: &Path) -> io::Result<Option<bool>> {
        if is_far(host) {
            return Ok(self.network.stat(host)?.map(|it| it.is_dir));
        }
        match fs::symlink_metadata(host) {
            Ok(about) => Ok(Some(about.is_dir())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn is_taken(&self, host: &Path, file: &Path) -> io::Result<bool> {
        if !is_far(host) {
            return Ok(is_taken(host, file));
        }
        // With other letters it can be the file itself. `Network::rename` finds out.
        let in_small = |it: &Path| it.to_string_lossy().to_lowercase();
        Ok(in_small(host) != in_small(file) && self.look(host)?.is_some())
    }

    fn free(&self, host: &Path) -> io::Result<PathBuf> {
        match is_far(host) {
            true => Ok(self.network.free(host)?),
            false => Ok(free(host)),
        }
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        match (network::server(from), network::server(to)) {
            (None, None) => rename(from, to),
            (from_server, to_server) if from_server == to_server => {
                Ok(self.network.rename(from, to)?)
            }
            _ => Err(io::ErrorKind::CrossesDevices.into()),
        }
    }

    fn print(&self, host: &Path) -> Option<u64> {
        match is_far(host) {
            true => self.network.print(host).ok(),
            false => Some(print(host)),
        }
    }

    /// Copy or move a file into a folder. Returns false if there was nothing to do or it was skipped.
    fn put(&mut self, from: &Path, folder: &Path, name: OsString, moves: bool) -> io::Result<bool> {
        let source = self.linux().host(from);
        let into = self.linux().content(folder);
        let is_folder = self.look(&source)?.ok_or(io::ErrorKind::NotFound)?;
        if is_folder && into.starts_with(&source) {
            return Err(io::Error::other(INTO_ITSELF));
        }
        if moves && into.join(&name) == source {
            return Ok(false);
        }
        let origin = moves.then(|| Origin::Moved(from.to_owned()));
        self.make(&source, folder, name, origin, &|it, target| match moves {
            true => it.shift(from, &source, target),
            false => it.whole(target, it.copy(&source, target)),
        })
    }

    fn receive(&mut self, called: &Path, content: &File, folder: &Path) -> io::Result<()> {
        // Another app chose that. It must not get out of the folder, or into what PRoot knows.
        let mut name = name(called);
        if name.is_empty() || is_hidden(&name) {
            name = "File".into();
        }
        let nowhere = Path::new("");
        self.make(nowhere, folder, name.into(), None, &|it, target| {
            if !is_far(target) {
                return it.whole(target, it.copy_content(content, target, 0o644));
            }
            let copy = it.linux().content(Path::new("/tmp")).join(unique());
            let result = it.copy_content(content, &copy, 0o600);
            let result = result.and_then(|_| it.copy(&copy, target));
            let _ = it.remove(&copy, false);
            result
        })
        .map(drop)
    }

    /// Let `run` make a file with this name in a folder. Without an `origin` it is a new one.
    /// Returns false if it was skipped.
    fn make(
        &mut self,
        source: &Path,
        folder: &Path,
        name: OsString,
        origin: Option<Origin>,
        run: &dyn Fn(&Self, &Path) -> io::Result<()>,
    ) -> io::Result<bool> {
        let mut target = self.linux().content(folder).join(&name);
        // What gets replaced stays until that worked. On a server, where others need it and which
        // may not answer later, it even keeps its name until then.
        let (mut old, mut new) = (None, None);
        if origin.is_none() && is_same(source, &target) {
            target = self.free(&target)?;
        } else if self.is_taken(&target, source)? {
            let mount = self.linux().real(folder).join(&name);
            match self.ask(name.to_string_lossy().into_owned())? {
                Answer::Skip => {
                    // Not worth asking a server.
                    if !is_far(source) {
                        weigh(source, &mut |_, size| self.step(size + FILE).is_ok());
                    }
                    return Ok(false);
                }
                Answer::KeepBoth => target = self.free(&target)?,
                Answer::Replace if source.starts_with(&target) => {
                    return Err(io::Error::other(INTO_ITSELF));
                }
                // Android's storage would hide it.
                Answer::Replace if self.linux().shared.contains(&mount) => {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                Answer::Replace if is_far(&target) => new = Some(self.free(&target)?),
                Answer::Replace => {
                    let aside = free(&target);
                    rename(&target, &aside)?;
                    old = Some(aside);
                }
            }
        }
        let result = run(self, new.as_ref().unwrap_or(&target));
        let result = result.and_then(|_| match &new {
            Some(new) => Ok(self.network.replace(new, &target)?),
            None => Ok(()),
        });
        let replaced = old.is_some() || new.is_some();
        match old {
            Some(old) if result.is_ok() => self.remove(&old, false)?,
            Some(old) if !exists(&target) => rename(&old, &target)?,
            _ => {}
        }
        result?;
        let made = folder.join(target.file_name().unwrap_or_default());
        let origin = match origin {
            _ if replaced => Origin::Replaced,
            Some(origin) => origin,
            None => Origin::New(self.print(&target)),
        };
        self.made.push((made, origin));
        Ok(true)
    }

    fn ask(&mut self, name: String) -> io::Result<Answer> {
        if let Some(answer) = self.for_all {
            return Ok(answer);
        }
        let _ = self.news.send(News::Conflict(name, self.several));
        self.tools.ctx.request_repaint();
        // Without an answer the window was closed.
        let (answer, for_all) = self
            .answers
            .recv()
            .map_err(|_| io::ErrorKind::Interrupted)?;
        self.step(0)?;
        self.for_all = for_all.then_some(answer);
        Ok(answer)
    }

    fn shift(&self, from: &Path, source: &Path, target: &Path) -> io::Result<()> {
        match self.rename(source, target) {
            Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
                self.expect(&[from.to_owned()]);
                self.whole(target, self.copy(source, target))?;
                self.remove(source, false)
            }
            result => result,
        }
    }

    /// All of a copy, or nothing.
    fn whole(&self, target: &Path, result: io::Result<()>) -> io::Result<()> {
        // If it exists already, it is someone else's. On a server it has another name until then.
        let is_ours = |it: &io::Error| it.kind() != io::ErrorKind::AlreadyExists;
        if !is_far(target) && result.as_ref().is_err_and(is_ours) {
            let _ = self.remove(target, false);
        }
        result
    }

    fn copy(&self, source: &Path, target: &Path) -> io::Result<()> {
        if is_far(source) || is_far(target) {
            return self.transfer(source, target);
        }
        let kind = fs::symlink_metadata(source)?.file_type();
        if kind.is_dir() {
            self.linux()
                .create_folder(target, self.linux().mode(source))?;
            for entry in fs::read_dir(source)? {
                let entry = entry?;
                if !is_hidden(&entry.file_name().to_string_lossy()) {
                    let result = self.copy(&entry.path(), &target.join(entry.file_name()));
                    result.map_err(|error| match error.kind() {
                        // `whole` must not take it for someone else's.
                        io::ErrorKind::AlreadyExists => io::Error::other(SAME_NAMES),
                        _ => error,
                    })?;
                }
            }
            return self.step(FILE);
        }
        let hard_link = hard_link(source);
        if kind.is_symlink() && hard_link.is_none() {
            symlink(fs::read_link(source)?, target).map_err(|error| match is_android(target) {
                true => io::Error::other(NO_LINKS),
                false => error,
            })?;
            return self.step(FILE);
        }
        if kind.is_fifo() || kind.is_socket() {
            return self.step(FILE);
        }
        let source = hard_link.as_deref().unwrap_or(source);
        // Files on Android's storage have no modes of their own.
        let mode = match is_android(source) {
            true => 0o644,
            false => self.linux().mode(source),
        };
        self.copy_content(&File::open(source)?, target, mode)
    }

    fn transfer(&self, source: &Path, target: &Path) -> io::Result<()> {
        let is_folder = self.look(source)?.ok_or(io::ErrorKind::NotFound)?;
        // rclone leaves out links, and a move would lose them.
        let has_links = !is_far(source)
            && !weigh(source, &mut |path, _| {
                fs::read_link(path).is_err() || hard_link(path).is_some()
            });
        if has_links {
            return Err(io::Error::other(NO_LINKS));
        }
        let before = self.progress.done.load(Relaxed);
        let progress = |done| self.progress.done.store(before + done, Relaxed);
        Ok(self.network.copy(source, target, is_folder, &progress)?)
    }

    fn copy_content(&self, from: &File, target: &Path, mode: u32) -> io::Result<()> {
        let to = File::create_new(target)?;
        self.pour(from, &to)?;
        if let Ok(modified) = from.metadata()?.modified() {
            let _ = to.set_modified(modified);
        }
        self.linux().own(target, mode)?;
        self.step(FILE)
    }

    fn pour(&self, mut from: &File, mut to: &File) -> io::Result<()> {
        let mut chunk = vec![0; CHUNK];
        loop {
            let length = from.read(&mut chunk)?;
            if length == 0 {
                return Ok(());
            }
            to.write_all(&chunk[..length])?;
            self.step(length as u64)?;
        }
    }

    /// `counts` if this is what the progress is about.
    fn remove(&self, host: &Path, counts: bool) -> io::Result<()> {
        if is_far(host) {
            return Ok(self.network.remove(host)?);
        }
        let about = fs::symlink_metadata(host)?;
        let size = if about.is_dir() {
            for entry in fs::read_dir(host)?.flatten() {
                if !is_hidden(&entry.file_name().to_string_lossy()) {
                    self.remove(&entry.path(), counts)?;
                }
            }
            // The owners of files that are gone.
            for record in fs::read_dir(host)?.flatten().filter(is_owner_record) {
                fs::remove_file(record.path())?;
            }
            fs::remove_dir(host)?;
            0
        } else {
            let size = size(host, &about);
            let link = hard_link(host);
            fs::remove_file(host)?;
            link.map_or(Ok(()), |file| release(&file))?;
            size
        };
        let _ = fs::remove_file(owner_record(host));
        match counts {
            true => self.step(size + FILE),
            false => Ok(()),
        }
    }

    fn delete(&self, path: &Path) -> io::Result<()> {
        let host = self.linux().host(path);
        self.remove(&host, true)?;
        self.forget(path);
        Ok(())
    }

    /// Where it was before it got into the trash.
    fn forget(&self, path: &Path) {
        if path.parent() == Some(&self.linux().trash()) {
            let info = self.linux().content(&trash_info(path));
            let _ = self.remove(&info, false);
        }
    }

    /// See the Trash specification of freedesktop.org.
    fn trash(&mut self, path: &Path) -> io::Result<()> {
        let linux = self.tools.linux.clone();
        let folder = linux.trash();
        for folder in [folder.clone(), folder.with_file_name("info")] {
            linux.create_folders(&linux.content(&folder))?;
        }
        let real = linux
            .real(path.parent().unwrap_or(path))
            .join(raw_name(path));
        let address = reqwest::Url::from_file_path(real);
        let address = address.map_err(|_| io::ErrorKind::InvalidInput)?;
        let date = Date::now().for_trash();
        // Its name can be as long as possible, and more is added to it here.
        let name = name(path);
        let start = &name[..name.floor_char_boundary(230)];
        let name = self::name(&free(&linux.content(&folder).join(start)));
        let info = linux.content(&trash_info(&folder.join(&name)));
        fs::write(
            &info,
            format!(
                "[Trash Info]\nPath={}\nDeletionDate={date}\n",
                address.path()
            ),
        )?;
        linux.own(&info, 0o600)?;
        let result = self.put(path, &folder, name.into(), true);
        if result.is_err() {
            let _ = self.remove(&info, false);
        }
        result.map(drop)
    }

    fn restore(&mut self, path: &Path) -> io::Result<()> {
        let linux = self.tools.linux.clone();
        let info = linux.content(&trash_info(path));
        let text = fs::read_to_string(&info).map_err(|_| io::Error::other(FROM_NOWHERE))?;
        let from = text.lines().find_map(|it| it.strip_prefix("Path="));
        let from = from.and_then(|it| dbus::path(&format!("file://{it}")));
        let from = from.ok_or_else(|| io::Error::other(FROM_NOWHERE))?;
        self.bring_back(path, &from)
    }

    fn bring_back(&mut self, path: &Path, from: &Path) -> io::Result<()> {
        let folder = from.parent().unwrap_or(Path::new("/"));
        let host = self.linux().content(folder);
        if !is_far(&host) {
            self.linux().create_folders(&host)?;
        }
        if self.put(path, folder, raw_name(from), true)? {
            self.forget(path);
        }
        Ok(())
    }

    fn undo(&mut self, path: &Path, origin: Origin) -> io::Result<()> {
        let host = self.linux().host(path);
        self.look(&host)?.ok_or(io::ErrorKind::NotFound)?;
        match origin {
            Origin::Moved(from) if from.parent() == Some(&self.linux().trash()) => self.trash(path),
            Origin::Moved(from) if self.is_taken(&self.linux().host(&from), &host)? => {
                Err(io::Error::other(TAKEN))
            }
            Origin::Moved(from) => self.bring_back(path, &from),
            Origin::New(Some(before)) if self.print(&host) == Some(before) => {
                self.remove(&host, false)
            }
            Origin::New(_) => Err(io::Error::other(CHANGED)),
            Origin::Replaced => Err(io::Error::other(REPLACED)),
        }
    }

    fn command(&mut self, command: &str, made: &Path) -> io::Result<()> {
        let command = format!("made={}; {command}", quote(made));
        let mut process = arch(&command, Some(&self.linux().user));
        process.stdin(Stdio::null()).stdout(Stdio::null());
        let mut child = process.spawn()?;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if self.step(0).is_err() {
                child.kill()?;
            }
            thread::sleep(Duration::from_millis(50));
        };
        if self.progress.cancelled.load(Relaxed) {
            let _ = self.remove(&self.linux().host(made), false);
        }
        let origin = Origin::New(self.print(&self.linux().host(made)));
        self.made.push((made.to_owned(), origin));
        match status.success() {
            true => Ok(()),
            false => Err(io::Error::other("it didn't work")),
        }
    }
}

/// Within Android's storage or within that of Linux, along with what PRoot knows about a file.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    if is_same(from, to) {
        // Android's storage ignores case, and renaming a file to itself does nothing.
        let aside = free(to);
        fs::rename(from, &aside)?;
        return fs::rename(aside, to);
    }
    fs::rename(from, to)?;
    // Whoever had this name before may have left one.
    let _ = fs::remove_file(owner_record(to));
    let _ = fs::rename(owner_record(from), owner_record(to));
    Ok(())
}

/// One hard link less leads to this file. PRoot counts them in the size of another one, and locks
/// the folder of both meanwhile.
fn release(file: &Path) -> io::Result<()> {
    let folder = File::open(file.parent().unwrap_or(file))?;
    folder.lock()?;
    let counter = file.with_extension("links");
    let links = fs::OpenOptions::new().write(true).open(&counter)?;
    let left = links.metadata()?.len().saturating_sub(1);
    links.set_len(left)?;
    if left == 0 {
        fs::remove_file(file)?;
        let _ = fs::remove_file(owner_record(file));
        fs::remove_file(counter)?;
    }
    Ok(())
}

/// Of the file itself, if this is a hard link to it.
fn size(host: &Path, about: &fs::Metadata) -> u64 {
    let file = hard_link(host).and_then(|it| fs::metadata(it).ok());
    file.map_or(about.len(), |it| it.len())
}

/// Tell the size of everything in there one by one, for as long as `count` returns true.
pub fn weigh(host: &Path, count: &mut dyn FnMut(&Path, u64) -> bool) -> bool {
    let Ok(about) = fs::symlink_metadata(host) else {
        return true;
    };
    if !about.is_dir() {
        return count(host, size(host, &about));
    }
    let entries = fs::read_dir(host).into_iter().flatten().flatten();
    let mut entries = entries.filter(|it| !is_hidden(&it.file_name().to_string_lossy()));
    count(host, 0) && entries.all(|it| weigh(&it.path(), count))
}

/// What tells whether anything in there changed.
pub fn print(host: &Path) -> u64 {
    let mut all = 0_u64;
    weigh(host, &mut |path, size| {
        let mut hasher = DefaultHasher::new();
        path.strip_prefix(host).ok().hash(&mut hasher);
        let about = fs::symlink_metadata(path).ok();
        // PRoot's records also change the date of a folder.
        if let Some(it) = about.filter(|it| !it.is_dir()) {
            (size, it.ino(), it.mtime(), it.mtime_nsec()).hash(&mut hasher);
        }
        // They can come in any order.
        all = all.wrapping_add(hasher.finish());
        true
    });
    all
}

/// On a server.
fn is_far(path: &Path) -> bool {
    network::server(path).is_some()
}

fn exists(host: &Path) -> bool {
    fs::symlink_metadata(host).is_ok()
}

/// By something else than this file, which can have the same name in other letters.
pub fn is_taken(host: &Path, file: &Path) -> bool {
    exists(host) && !is_same(host, file)
}

/// Both names lead to one file.
fn is_same(one: &Path, other: &Path) -> bool {
    let id = |it| fs::symlink_metadata(it).map(|it| (it.dev(), it.ino())).ok();
    one == other || id(one).is_some_and(|it| Some(it) == id(other))
}

pub fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// It needn't be UTF-8.
fn raw_name(path: &Path) -> OsString {
    path.file_name().unwrap_or_default().to_owned()
}

/// Add a number to the name of a file until no other has it.
pub fn free(host: &Path) -> PathBuf {
    let mut all = numbered(host);
    all.find(|it| !exists(it))
        .unwrap_or_else(|| host.to_owned())
}

/// The path itself, and then with a number behind its name.
pub fn numbered(host: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    let (raw, name) = (raw_name(host), name(host));
    let (_, end) = split_name(&name);
    let stem = raw.as_bytes().strip_suffix(end.as_bytes());
    let (stem, end) = stem.map_or((raw.as_bytes(), ""), |it| (it, end));
    let (stem, end) = (OsStr::from_bytes(stem).to_owned(), end.to_string());
    let more = (2..).map(move |it| {
        let mut name = stem.clone();
        name.push(format!(" {it}{end}"));
        host.with_file_name(name)
    });
    std::iter::once(host.to_owned()).chain(more)
}

/// Before and from the dot of its extension.
pub fn split_name(name: &str) -> (&str, &str) {
    let is_end = |it: &str| (2..=6).contains(&it.len()) && !it.contains(' ');
    let end = name.rfind('.').filter(|at| *at > 0 && is_end(&name[*at..]));
    let (mut stem, _) = name.split_at(end.unwrap_or(name.len()));
    if end.is_some() && stem.len() > 4 {
        stem = stem.strip_suffix(".tar").unwrap_or(stem);
    }
    (stem, &name[stem.len()..])
}

fn trash_info(path: &Path) -> PathBuf {
    let folder = path.parent().unwrap_or(path).with_file_name("info");
    folder.join(format!("{}.trashinfo", name(path)))
}
