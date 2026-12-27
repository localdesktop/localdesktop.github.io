//! Files on servers that are open in an app. It gets a copy, and what it saves there goes back.

use std::{
    collections::{HashMap, HashSet},
    ffi::{OsStr, OsString},
    fs, io,
    mem::MaybeUninit,
    os::{fd::OwnedFd, unix::ffi::OsStrExt},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, MutexGuard, Once, PoisonError},
    thread,
    time::{Duration, SystemTime},
};

use rustix::{
    fs::inotify::{self, CreateFlags, WatchFlags},
    io::Errno,
};

use super::{
    folder::Tools,
    jobs::{free, name},
    linux::Linux,
    network::{unique, Network, Problem, Stamp},
};
use crate::android::proot::apps::notify;

/// Below the user's home. Every copy has a folder of its own there.
const COPIES: &str = ".cache/localdesktop/network";
/// Apps save in several steps.
const CALM: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Loans {
    watch: Option<Arc<OwnedFd>>,
    /// The folder of a copy and the one on the server, by the number of its watch.
    folders: HashMap<i32, (PathBuf, PathBuf)>,
    /// Which file on the server a copy is, and how that was when they were the same.
    files: HashMap<PathBuf, (PathBuf, Option<Stamp>)>,
    /// Copies that the server didn't get like this.
    unsent: HashSet<PathBuf>,
}

static LOANS: LazyLock<Mutex<Loans>> = LazyLock::new(Mutex::default);

fn loans() -> MutexGuard<'static, Loans> {
    LOANS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Returns where the copy is in Linux. `fetch` makes it, unless there is one already.
pub fn borrow(
    network: &Network,
    file: &Path,
    fetch: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    // In the end it deletes all copies.
    keep_unsent();
    let linux = &network.tools.linux;
    let stamp = Some(network.stamp(file)?.ok_or(Problem::Missing)?);
    let same = (file.to_owned(), stamp);
    {
        let loans = loans();
        let mut copies = loans.files.iter().filter(|(_, it)| **it == same);
        let copy = copies.find(|(it, _)| it.exists() && !loans.unsent.contains(*it));
        if let Some((copy, _)) = copy {
            return Ok(linux.seen(copy));
        }
    }
    let folder = linux.content(&linux.home.join(COPIES)).join(unique());
    linux.create_folders(&folder)?;
    let copy = folder.join(name(file));
    fetch(&copy)?;
    mark(&copy, fs::metadata(&copy)?.modified()?)?;
    let mut loans = loans();
    let watch = match &loans.watch {
        Some(it) => it.clone(),
        None => {
            let watch = Arc::new(inotify::init(CreateFlags::CLOEXEC)?);
            let (tools, inotify) = (network.tools.clone(), watch.clone());
            thread::spawn(move || keep_sending(&tools, &inotify));
            loans.watch.insert(watch).clone()
        }
    };
    let saved = WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO;
    let id = inotify::add_watch(&watch, &folder, saved)?;
    let home = file.parent().unwrap_or(file).to_owned();
    loans.folders.insert(id, (folder, home));
    loans.files.insert(copy.clone(), same);
    Ok(linux.seen(&copy))
}

/// Has the date of a copy as it was when the server got it.
fn marker(copy: &Path) -> PathBuf {
    let name = name(copy);
    let start = &name[..name.floor_char_boundary(200)];
    copy.with_file_name(format!(".{start}.sent"))
}

fn mark(copy: &Path, modified: SystemTime) -> io::Result<()> {
    fs::File::create(marker(copy))?.set_modified(modified)
}

/// The date of a copy, or of something new next to it, if the server doesn't have it like that.
fn unsent(copy: &Path) -> Option<SystemTime> {
    let about = fs::metadata(copy).ok().filter(fs::Metadata::is_file)?;
    let modified = about.modified().ok()?;
    let sent = fs::metadata(marker(copy)).and_then(|it| it.modified()).ok();
    // Apps keep locks and drafts there, too.
    let name = name(copy).to_lowercase();
    let is_draft = name.starts_with(['.', '~', '#'])
        || [".tmp", ".part", ".partial", ".bak", ".swp", "~"]
            .iter()
            .any(|it| name.ends_with(it));
    (sent != Some(modified) && (sent.is_some() || !is_draft)).then_some(modified)
}

fn keep_sending(tools: &Tools, watch: &OwnedFd) {
    let mut buffer = [MaybeUninit::<u8>::uninit(); 4096];
    let mut events = inotify::Reader::new(watch, &mut buffer);
    let mut saved: Vec<(i32, OsString)> = Vec::new();
    loop {
        match events.next() {
            Ok(event) => {
                let name = event.file_name().map(|it| OsStr::from_bytes(it.to_bytes()));
                saved.extend(name.map(|it| (event.wd(), it.to_owned())));
            }
            Err(Errno::INTR) => {}
            Err(error) => return log::error!("Nothing is sent to servers anymore: {error}"),
        }
        if events.is_buffer_empty() {
            thread::sleep(CALM);
            saved.sort();
            saved.dedup();
            let network = Network::new(tools, || true);
            for (id, name) in saved.drain(..) {
                send(&network, id, &name);
            }
        }
    }
}

fn send(network: &Network, id: i32, name: &OsStr) {
    let (copy, (target, known)) = {
        let loans = loans();
        let Some((folder, home)) = loans.folders.get(&id) else {
            return;
        };
        let copy = folder.join(name);
        let loan = loans.files.get(&copy).cloned();
        (copy, loan.unwrap_or_else(|| (home.join(name), None)))
    };
    let Some(modified) = unsent(&copy) else {
        return;
    };
    // The app may go on with the copy meanwhile.
    let still = copy.with_file_name(".still");
    let sent = fs::copy(&copy, &still)
        .map_err(|_| Problem::Full)
        .and_then(|_| network.bring_back(&still, &target, &known));
    let _ = fs::remove_file(&still);
    let name = self::name(&target);
    match sent {
        Ok((place, stamp)) => {
            if place != target {
                let other = self::name(&place);
                notify(
                    &format!("“{name}” is different on the server. Yours is “{other}”"),
                    0,
                );
            }
            let _ = mark(&copy, modified);
            let mut loans = loans();
            loans.unsent.remove(&copy);
            loans.files.insert(copy, (place, stamp));
        }
        Err(problem) => {
            log::warn!("Failed to send a file to its server: {problem:?}");
            if keep(&network.tools.linux, &copy, modified).is_err() {
                notify(&format!("“{name}” wasn't sent. Save it somewhere else"), 0);
            }
            loans().unsent.insert(copy);
        }
    }
}

/// In the downloads, for the user to send it.
fn keep(linux: &Linux, copy: &Path, modified: SystemTime) -> io::Result<()> {
    let folder = linux.content(&linux.home.join("Downloads"));
    linux.create_folders(&folder)?;
    let kept = free(&folder.join(name(copy)));
    fs::copy(copy, &kept)?;
    linux.own(&kept, 0o644)?;
    let _ = mark(copy, modified);
    let name = name(&kept);
    notify(&format!("“{name}” wasn't sent. It is in Downloads"), 0);
    Ok(())
}

/// Before anything is borrowed: what was saved right before the desktop ended is still there.
pub fn keep_unsent() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(linux) = Linux::new() else { return };
        let copies = linux.content(&linux.home.join(COPIES));
        let inner = |folder: &Path| fs::read_dir(folder).into_iter().flatten().flatten();
        let mut files = inner(&copies).flat_map(|it| inner(&it.path()));
        let is_safe = files.all(|it| {
            let copy = it.path();
            unsent(&copy).is_none_or(|it| keep(&linux, &copy, it).is_ok())
        });
        if is_safe {
            let _ = fs::remove_dir_all(&copies);
        }
    });
}
