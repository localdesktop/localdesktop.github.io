//! Hard links as symlinks: Android refuses `link()` in app data.
//!
//! The first `link(a, b)` moves `a` to `ROOTFS/.proot.l2s/INODE` and makes both names symlinks to
//! it (absolute host paths). There it stays under the same path until its last name is gone, so
//! the names and their folders can be moved and deleted like any other, and a syscall whose path
//! was translated just before another process links or unlinks still finds the file. The size of
//! `INODE.links` is the number of names.
//!
//! [`crate::path`] takes such a symlink for the file it leads to, so only `linkat`, `unlinkat` and
//! `renameat*`, which work on names, are left to do here. Tracers take turns with a lock, and a
//! name goes before its count and comes after it: being killed in between, or the kernel replacing
//! a name that just became a hard link, can only leave a file behind that nobody needs.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::iter::successors;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::arch::nr;
use crate::config::Config;
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::ext::fake_id0::{Meta, MetaPath};
use crate::path;
use crate::syscall::{PathArg, Syscall};
use crate::tracee::Tracee;
use crate::{error, sys};

/// In the rootfs. The prefix `.proot` hides it (see [`super::hidden_files`]).
pub const FOLDER: &str = ".proot.l2s";
/// In that folder: older installs were brought to this format.
const UPGRADED: &str = "upgraded";
/// Prefixes of hidden names in the older format. Versions 3.0.0 and 3.0.1 used the second one.
const OLD_PREFIXES: [&[u8]; 2] = [b".proot.l2s.", b".l2s."];

const DELETED_SUFFIX: &[u8] = b" (deleted)";
/// How many opened files [`Global`] remembers.
const MAX_OPENED: usize = 4096;

#[derive(Default)]
pub struct Global {
    /// The guest path that files with hard links were last opened by, for `/proc/<pid>/fd/N`.
    opened: HashMap<PathBuf, PathBuf>,
}

pub const TRAPPED: &[i64] = &[nr::LINKAT, nr::UNLINKAT, nr::RENAMEAT, nr::RENAMEAT2];

pub fn enter(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let cfg = &ctx.cfg;
    let done = match (sc.nr, sc.path(1), sc.path(3)) {
        (nr::LINKAT, Some(old), Some(new)) => {
            let follow = sc.args[4] & libc::AT_SYMLINK_FOLLOW as u64 != 0;
            link(cfg, t, old, &new.host, follow).map(|()| true)
        }
        (nr::UNLINKAT, Some(name), _) if sc.args[2] & libc::AT_REMOVEDIR as u64 == 0 => {
            unlink(cfg, &name.host)
        }
        (nr::RENAMEAT, Some(old), Some(new)) => rename(cfg, &old.host, &new.host),
        (nr::RENAMEAT2, Some(old), Some(new)) if sc.args[4] == 0 => {
            rename(cfg, &old.host, &new.host)
        }
        (nr::OPENAT | nr::OPENAT2, Some(name), _) if is_linked(cfg, &name.host) => {
            let opened = &mut ctx.ext.link2symlink.opened;
            if opened.len() == MAX_OPENED {
                opened.clear();
            }
            opened.insert(name.host.clone(), name.guest.clone());
            return Ok(());
        }
        _ => return Ok(()),
    };
    match done {
        Ok(true) => sc.skip(0),
        // The kernel refuses it as well, and then `fake_id0::dac` helps root.
        Ok(false) | Err(Errno::EACCES) => {}
        Err(e) => return Err(e),
    }
    Ok(())
}

/// Whether host path `file` is where files with hard links are.
pub fn is_linked(cfg: &Config, file: impl AsRef<Path>) -> bool {
    file.as_ref().parent() == Some(&cfg.links)
}

/// The file behind host path `name` when that is a hard link.
pub fn hard_link(cfg: &Config, name: &Path) -> Option<PathBuf> {
    path::read_link(name)
        .ok()
        .map(|target| PathBuf::from(OsStr::from_bytes(&target)))
        .filter(|target| is_linked(cfg, target))
}

/// How many names host path `file` has, if it is one with hard links.
pub fn count(cfg: &Config, file: &Path) -> Option<u32> {
    let counter = is_linked(cfg, file).then(|| counter(file))?;
    Some(fs::metadata(counter).ok()?.len() as u32)
}

/// A guest path of `file`, which is open: the one it was opened by, if that still is its name.
pub fn opened_name(ctx: &Ctx, t: &Tracee, file: &Path) -> Option<PathBuf> {
    let name = ctx.ext.link2symlink.opened.get(file)?;
    let host = path::to_host(ctx.cfg_of(t), name);
    (hard_link(&ctx.cfg, &host)? == file).then(|| name.clone())
}

fn link(cfg: &Config, t: &Tracee, old: &PathArg, new: &Path, follow: bool) -> Result<()> {
    if !follow {
        return make_link(cfg, &old.host, new);
    }
    if let Some(copied) = link_deleted_proc_fd(t, old, new) {
        return copied;
    }
    // `/proc/self/fd/N` of a named file: link that file.
    let named = proc_fd_path(t, old.host.as_os_str().as_bytes())
        .and_then(|proc| fs::read_link(proc).ok())
        .filter(|file| file.starts_with(&cfg.rootfs));
    make_link(cfg, named.as_deref().unwrap_or(&old.host), new)
}

/// `linkat("/proc/self/fd/N", path, AT_SYMLINK_FOLLOW)` on an unlinked file (`O_TMPFILE`):
/// there is nothing to link to, so the content is copied. `None` when `old` isn't such a file.
fn link_deleted_proc_fd(t: &Tracee, old: &PathArg, new: &Path) -> Option<Result<()>> {
    let proc = proc_fd_path(t, old.host.as_os_str().as_bytes())
        .or_else(|| proc_fd_path(t, old.guest_raw.as_os_str().as_bytes()))?;
    let target = fs::read_link(&proc).ok()?;
    if !target.as_os_str().as_bytes().ends_with(DELETED_SUFFIX) {
        return None;
    }
    let meta = fs::metadata(&proc).ok()?;
    if !meta.is_file() {
        return None;
    }
    let src = File::open(&proc).ok()?;
    let mode = meta.mode() & 0o777;
    let copied = copy_to_new(src, new, mode).map_err(Errno::from);
    if copied.is_ok() {
        let cred = &t.ext.fake_id0.cred;
        if let Some(m) = MetaPath::of(new) {
            let _ = m.write(&Meta {
                mode,
                uid: cred.uid.fs,
                gid: cred.gid.fs,
            });
        }
    }
    Some(copied)
}

fn copy_to_new(mut src: File, path: &Path, mode: u32) -> io::Result<()> {
    let mut dst = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)?;
    io::copy(&mut src, &mut dst)?;
    Ok(())
}

/// Host path of the tracee's `/proc/{self,thread-self,PID}/fd/N`.
fn proc_fd_path(t: &Tracee, guest: &[u8]) -> Option<PathBuf> {
    let rest = guest.strip_prefix(b"/proc/")?;
    let slash = rest.iter().position(|&c| c == b'/')?;
    let pid = match &rest[..slash] {
        b"self" => t.tgid,
        b"thread-self" => t.pid,
        digits => parse_decimal(digits)?,
    };
    let fd = parse_decimal(rest[slash + 1..].strip_prefix(b"fd/")?)?;
    Some(PathBuf::from(format!("/proc/{pid}/fd/{fd}")))
}

fn parse_decimal(s: &[u8]) -> Option<i32> {
    if s.is_empty() || !s.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(s).ok()?.parse().ok()
}

/// Makes `new` another name of `old`.
fn make_link(cfg: &Config, old: &Path, new: &Path) -> Result<()> {
    let _lock = lock(cfg)?;
    // Another tracer may just have made it a hard link.
    let old = &hard_link(cfg, old).unwrap_or_else(|| old.to_path_buf());
    let about = fs::symlink_metadata(old)?;
    if fs::symlink_metadata(new).is_ok() {
        return Err(Errno::EEXIST);
    }
    match (old.starts_with(&cfg.rootfs), new.starts_with(&cfg.rootfs)) {
        (true, true) if !about.is_dir() => {}
        (true, false) | (false, true) => return Err(Errno::EXDEV),
        _ => return Err(Errno::EPERM),
    }
    if about.is_symlink() {
        // Nobody can change a symlink, so a copy does.
        symlink(fs::read_link(old)?, new)?;
        if let (Some(from), Some(to)) = (MetaPath::of(old), MetaPath::of(new)) {
            if let Some(meta) = from.read() {
                let _ = to.write(&meta);
            }
        }
        return Ok(());
    }
    let file = if is_linked(cfg, old) {
        add(old, 1)?;
        old.clone()
    } else {
        move_in(cfg, old, about.ino())?
    };
    symlink(&file, new).inspect_err(|_| release(&file))?;
    Ok(())
}

/// `unlink(name)`, or `false` when it is no hard link.
fn unlink(cfg: &Config, name: &Path) -> Result<bool> {
    let Some((_lock, file)) = locked(cfg, name)? else {
        return Ok(false);
    };
    fs::remove_file(name)?;
    release(&file);
    Ok(true)
}

/// `rename(old, new)`, or `false` when no hard link is replaced.
fn rename(cfg: &Config, old: &Path, new: &Path) -> Result<bool> {
    let Some((_lock, file)) = locked(cfg, new)? else {
        return Ok(false);
    };
    // As rename(2) says, nothing happens to two names of the same file.
    if hard_link(cfg, old).as_ref() != Some(&file) {
        fs::rename(old, new)?;
        move_meta(old, new);
        release(&file);
    }
    Ok(true)
}

/// Nobody else changes hard links until this is dropped.
fn lock(cfg: &Config) -> Result<File> {
    // Without `--link2symlink` it doesn't exist.
    let folder = File::open(&cfg.links).map_err(|_| Errno::EPERM)?;
    folder.lock()?;
    Ok(folder)
}

/// The file behind `name` when that is a hard link, which then stays one.
fn locked(cfg: &Config, name: &Path) -> Result<Option<(File, PathBuf)>> {
    if hard_link(cfg, name).is_none() {
        return Ok(None);
    }
    let lock = lock(cfg)?;
    Ok(hard_link(cfg, name).map(|file| (lock, file)))
}

/// Moves `old` to the linked files and leaves the first of its two names there.
fn move_in(cfg: &Config, old: &Path, inode: u64) -> Result<PathBuf> {
    let file = reserve(cfg, inode, 2)?;
    // In one step, so that nobody misses `old` and nothing gets lost.
    symlink(&file, &file)?;
    if !sys::exchange(old, &file) {
        let spare = cfg.links.join("spare");
        fs::rename(&file, &spare)?;
        fs::rename(old, &file)?;
        fs::rename(&spare, old)?;
    }
    move_meta(old, &file);
    Ok(file)
}

/// A new place among the linked files, for a file with that many names. Its inode number is only
/// taken in a copy of an install.
fn reserve(cfg: &Config, inode: u64, names: u64) -> io::Result<PathBuf> {
    let mut file = cfg.links.join(inode.to_string());
    while fs::symlink_metadata(&file).is_ok() {
        file.as_mut_os_string().push("-");
    }
    File::create(counter(&file))?.set_len(names)?;
    Ok(file)
}

fn counter(file: &Path) -> PathBuf {
    file.with_extension("links")
}

/// Changes the number of names of `file`, and returns it.
fn add(file: &Path, names: i64) -> io::Result<u64> {
    let counter = OpenOptions::new().write(true).open(counter(file))?;
    let count = counter.metadata()?.len().saturating_add_signed(names);
    counter.set_len(count)?;
    Ok(count)
}

/// A name of `file` is gone, and with the last one goes the file.
fn release(file: &Path) {
    if matches!(add(file, -1), Ok(0)) {
        let _ = fs::remove_file(file);
        if let Some(meta) = MetaPath::of(file) {
            meta.remove();
        }
        let _ = fs::remove_file(counter(file));
    }
}

/// The fake-root meta file goes where its file goes.
fn move_meta(from: &Path, to: &Path) {
    if let (Some(from), Some(to)) = (MetaPath::of(from), MetaPath::of(to)) {
        if !from.rename_to(&to) {
            to.remove();
        }
    }
}

/// Called before the guest starts.
pub fn init(cfg: &Config) {
    let _ = fs::create_dir(&cfg.links);
    let upgraded = cfg.links.join(UPGRADED);
    let result = lock(cfg).and_then(|_lock| {
        if !upgraded.exists() {
            upgrade(cfg)?;
            File::create(&upgraded)?;
        }
        Ok(())
    });
    if let Err(e) = result {
        error!("can't upgrade hard links: {e}");
    }
}

/// What [`upgrade`] finds in the rootfs.
#[derive(Default)]
struct Found {
    /// Hard links, of either format.
    names: Vec<PathBuf>,
    /// The hidden symlinks between names and files.
    middles: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

/// Older versions kept the file behind the hard link `a` next to it, as `.proot.l2s.a0001.0002`
/// with the number of names at the end, and the names led to the symlink `.proot.l2s.a0001`. Such
/// a folder lost its files when it was moved, and couldn't be deleted.
///
/// When this is cut short, the next start does the rest.
fn upgrade(cfg: &Config) -> Result<()> {
    let mut found = Found::default();
    find_links(cfg, &cfg.rootfs, &mut found)?;
    let mut files = HashMap::<_, (Option<PathBuf>, Vec<PathBuf>)>::new();
    // By the path they were made at, which the names lead to, although the folder may have moved.
    let mut middles = HashMap::<_, Vec<(PathBuf, PathBuf)>>::new();
    for old in found.files {
        let file = reserve(cfg, fs::symlink_metadata(&old)?.ino(), 0)?;
        let middle = old.with_extension("");
        let made_at = fs::read_link(&middle).map_or(middle.clone(), |it| it.with_extension(""));
        let made_there = middles.entry(made_at).or_default();
        made_there.push((middle, file.clone()));
        files.insert(file, (Some(old), Vec::new()));
    }
    // An earlier try got that far, or an older version was used again after it.
    let end_of = |link: &PathBuf| {
        let mut chain = successors(Some(link.clone()), |it| fs::read_link(it).ok()).take(5);
        chain.find(|it| is_linked(cfg, it))
    };
    for middle in &found.middles {
        if let Some(file) = end_of(middle) {
            let made_there = middles.entry(middle.clone()).or_default();
            made_there.push((middle.clone(), file));
        }
    }
    for name in found.names {
        let target = fs::read_link(&name)?;
        let shared = |middle: &Path| {
            let both = middle.components().zip(name.components());
            both.take_while(|(a, b)| a == b).count()
        };
        let nearest = middles.get(&target).and_then(|made_there| {
            let made_there = made_there.iter();
            made_there.max_by_key(|(middle, _)| (shared(middle), *middle == target))
        });
        let file = nearest.map(|(_, file)| file.clone());
        if let Some(file) = file.or_else(|| end_of(&name)) {
            files.entry(file).or_default().1.push(name);
        }
    }
    for (file, (old, names)) in files {
        File::create(counter(&file))?.set_len(names.len() as u64)?;
        // A symlink with hard links becomes several.
        let target = fs::read_link(old.as_ref().unwrap_or(&file)).unwrap_or(file.clone());
        // Those of a moved folder come first, as only the middle knows where it was made.
        let (working, broken): (Vec<_>, Vec<_>) = names.iter().partition(|name| name.exists());
        for name in broken {
            replace(cfg, name, &target)?;
        }
        if let Some(old) = old {
            replace(cfg, &old.with_extension(""), &file)?;
            fs::rename(&old, &file)?;
            move_meta(&old, &file);
        }
        for name in working {
            replace(cfg, name, &target)?;
        }
    }
    for middle in found.middles {
        fs::remove_file(middle)?;
    }
    Ok(())
}

fn find_links(cfg: &Config, folder: &Path, found: &mut Found) -> io::Result<()> {
    let is_old = |path: &Path| {
        let name = path.file_name().unwrap_or_default().as_bytes();
        OLD_PREFIXES.iter().any(|it| name.starts_with(it))
    };
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let (path, kind) = (entry.path(), entry.file_type()?);
        if kind.is_dir() {
            if path != cfg.links {
                find_links(cfg, &path, found)?;
            }
            continue;
        }
        let leads_in = kind.is_symlink() && {
            let target = fs::read_link(&path)?;
            is_old(&target) || is_linked(cfg, &target)
        };
        match (is_old(&path), leads_in) {
            (false, true) => found.names.push(path),
            (true, true) => found.middles.push(path),
            (true, false) => found.files.push(path),
            (false, false) => {}
        }
    }
    Ok(())
}

/// Makes `link` a symlink to `target` in one step.
fn replace(cfg: &Config, link: &Path, target: &Path) -> io::Result<()> {
    let spare = cfg.links.join("spare");
    let _ = fs::remove_file(&spare);
    symlink(target, &spare)?;
    fs::rename(spare, link)
}
