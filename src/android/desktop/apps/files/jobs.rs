//! Everything that changes files, on a thread.

use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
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
    folder::Tools,
    linux::{is_hidden, Linux},
    words::Date,
};
use crate::android::{
    desktop::{dbus, server::Received, session::quote},
    proot::{
        account::{hard_link, is_owner_record, owner_record},
        process::arch,
    },
};

/// What a file counts on top of its size, so that many small ones also make progress.
const FILE: u64 = 4096;
const CHUNK: usize = 1 << 20;
const INTO_ITSELF: &str = "it can't go into itself";
const FROM_NOWHERE: &str = "nobody knows where it was";
const NOT_OPEN: &str = "Android couldn't open them";
const SAME_NAMES: &str = "two names in it only differ in case";
const NO_LINKS: &str = "Android's storage can't hold links";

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
}

impl Task {
    fn label(&self) -> &'static str {
        match self {
            Self::Copy(..) | Self::Receive(..) => "Copying",
            Self::Move(..) => "Moving",
            Self::Trash(_) => "Moving to the trash",
            Self::Restore(_) => "Restoring",
            Self::Delete(_) => "Deleting",
            Self::Compress(..) => "Compressing",
            Self::Extract(..) => "Extracting",
        }
    }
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
        let label = task.label();
        let worker = Worker {
            tools: tools.clone(),
            progress: progress.clone(),
            news: sender,
            answers: receiver,
            for_all: None,
            several: false,
            made: Vec::new(),
        };
        thread::spawn(move || worker.run(task));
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

    /// From 0 to 1.
    pub fn progress(&self) -> Option<f32> {
        let total = self.progress.total.load(Relaxed);
        let done = self.progress.done.load(Relaxed);
        (total > 0).then(|| (done as f32 / total as f32).min(1.0))
    }
}

struct Worker {
    tools: Tools,
    progress: Arc<Progress>,
    news: Sender<News>,
    answers: Receiver<(Answer, bool)>,
    for_all: Option<Answer>,
    several: bool,
    made: Vec<PathBuf>,
}

impl Worker {
    fn run(mut self, task: Task) {
        let label = task.label();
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
                self.expect(&files);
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
                // The app that has them may take its time.
                while files.get().is_none() && self.step(0).is_ok() {
                    thread::sleep(Duration::from_millis(50));
                }
                let files = files.get().map_or(&[][..], Vec::as_slice);
                // Some come through a pipe, and nobody knows how much.
                let sizes = files.iter().map(|(_, it)| it.metadata().ok());
                let sizes = sizes.map(|it| it.filter(fs::Metadata::is_file));
                let total = sizes.map(|it| Some(it?.len() + FILE)).sum::<Option<_>>();
                self.progress.total.store(total.unwrap_or(0), Relaxed);
                let names = files.iter().map(|(name, _)| name.into()).collect();
                let mut contents = files.iter().map(|(_, it)| it);
                match files {
                    [] => Err(("files".into(), io::Error::other(NOT_OPEN))),
                    _ => self.each(names, |it, name| match contents.next() {
                        Some(content) => it.receive(name, content, &folder),
                        None => Ok(()),
                    }),
                }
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
        let _ = self.news.send(News::Done(self.made, error));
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

    fn step(&self, by: u64) -> io::Result<()> {
        self.progress.done.fetch_add(by, Relaxed);
        match self.progress.cancelled.load(Relaxed) {
            true => Err(io::ErrorKind::Interrupted.into()),
            false => Ok(()),
        }
    }

    fn expect(&self, files: &[PathBuf]) {
        for file in files {
            weigh(&self.linux().host(file), &mut |_, size| {
                self.progress.total.fetch_add(size + FILE, Relaxed);
                !self.progress.cancelled.load(Relaxed)
            });
        }
    }

    /// Copy or move a file into a folder. Returns false if there was nothing to do or it was skipped.
    fn put(&mut self, from: &Path, folder: &Path, name: OsString, moves: bool) -> io::Result<bool> {
        let source = self.linux().host(from);
        let into = self.linux().content(folder);
        let is_folder = fs::symlink_metadata(&source)?.is_dir();
        if is_folder && into.starts_with(&source) {
            return Err(io::Error::other(INTO_ITSELF));
        }
        if moves && into.join(&name) == source {
            return Ok(false);
        }
        self.make(&source, folder, name, &|it, target| match moves {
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
        self.make(nowhere, folder, name.into(), &|it, target| {
            it.whole(target, it.copy_content(content, target, 0o644))
        })
        .map(drop)
    }

    /// Let `run` make a file with this name in a folder. Returns false if it was skipped.
    fn make(
        &mut self,
        source: &Path,
        folder: &Path,
        name: OsString,
        run: &dyn Fn(&Self, &Path) -> io::Result<()>,
    ) -> io::Result<bool> {
        let mut target = self.linux().content(folder).join(&name);
        // What gets replaced stays until that worked.
        let mut old = None;
        if target == source {
            target = free(&target);
        } else if exists(&target) {
            let mount = self.linux().real(folder).join(&name);
            match self.ask(name.to_string_lossy().into_owned())? {
                Answer::Skip => {
                    weigh(source, &mut |_, size| self.step(size + FILE).is_ok());
                    return Ok(false);
                }
                Answer::KeepBoth => target = free(&target),
                Answer::Replace if source.starts_with(&target) => {
                    return Err(io::Error::other(INTO_ITSELF));
                }
                // Android's storage would hide it.
                Answer::Replace if self.linux().shared.contains(&mount) => {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                Answer::Replace => {
                    let aside = free(&target);
                    rename(&target, &aside)?;
                    old = Some(aside);
                }
            }
        }
        let result = run(self, &target);
        match old {
            Some(old) if result.is_ok() => self.remove(&old, false)?,
            Some(old) if !exists(&target) => rename(&old, &target)?,
            _ => {}
        }
        result?;
        let made = folder.join(target.file_name().unwrap_or_default());
        self.made.push(made);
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
        match rename(source, target) {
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
        // If it exists already, it is someone else's.
        if matches!(&result, Err(error) if error.kind() != io::ErrorKind::AlreadyExists) {
            let _ = self.remove(target, false);
        }
        result
    }

    fn copy(&self, source: &Path, target: &Path) -> io::Result<()> {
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
            symlink(fs::read_link(source)?, target).map_err(|error| {
                match target.starts_with("/sdcard") {
                    true => io::Error::other(NO_LINKS),
                    false => error,
                }
            })?;
            return self.step(FILE);
        }
        if kind.is_fifo() || kind.is_socket() {
            return self.step(FILE);
        }
        let source = hard_link.as_deref().unwrap_or(source);
        // Files on Android's storage have no modes of their own.
        let mode = match source.starts_with("/sdcard") {
            true => 0o644,
            false => self.linux().mode(source),
        };
        self.copy_content(&File::open(source)?, target, mode)
    }

    fn copy_content(&self, mut from: &File, target: &Path, mode: u32) -> io::Result<()> {
        let mut to = File::create_new(target)?;
        let mut chunk = vec![0; CHUNK];
        loop {
            let length = from.read(&mut chunk)?;
            if length == 0 {
                break;
            }
            to.write_all(&chunk[..length])?;
            self.step(length as u64)?;
        }
        if let Ok(modified) = from.metadata()?.modified() {
            let _ = to.set_modified(modified);
        }
        self.linux().own(target, mode)?;
        self.step(FILE)
    }

    /// `counts` if this is what the progress is about.
    fn remove(&self, host: &Path, counts: bool) -> io::Result<()> {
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
        let folder = from.parent().unwrap_or(Path::new("/"));
        linux.create_folders(&linux.content(folder))?;
        if self.put(path, folder, raw_name(&from), true)? {
            self.remove(&info, false)?;
        }
        Ok(())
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
        self.made.push(made.to_owned());
        match status.success() {
            true => Ok(()),
            false => Err(io::Error::other("it didn't work")),
        }
    }
}

/// Within Android's storage or within that of Linux, along with what PRoot knows about a file.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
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

pub fn exists(host: &Path) -> bool {
    fs::symlink_metadata(host).is_ok()
}

/// Both names lead to one file.
pub fn is_same(one: &Path, other: &Path) -> bool {
    let id = |it| fs::symlink_metadata(it).map(|it| (it.dev(), it.ino())).ok();
    id(one) == id(other)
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
    let (raw, name) = (raw_name(host), name(host));
    let (_, end) = split_name(&name);
    let stem = raw.as_bytes().strip_suffix(end.as_bytes());
    let (stem, end) = stem.map_or((raw.as_bytes(), ""), |it| (it, end));
    let more = (2..).map(|it| {
        let mut name = OsStr::from_bytes(stem).to_owned();
        name.push(format!(" {it}{end}"));
        host.with_file_name(name)
    });
    let mut all = std::iter::once(host.to_owned()).chain(more);
    all.find(|it| !exists(it))
        .unwrap_or_else(|| host.to_owned())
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
