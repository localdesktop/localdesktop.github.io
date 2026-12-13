//! Hard links as symlinks: Android refuses `link()` in app data. `link(a, b)` moves `a` to a hidden `.l2s.` file and makes both names symlinks to it, in the same on-disk format as PRoot's `--link2symlink` so existing installs keep working; `stat` shows the right link count and type, `unlink`/`rename` keep the scheme consistent.
//!
//! On disk (host paths, absolute): `a` and `b` are symlinks to the intermediate
//! `.proot.l2s.a0001`, itself a symlink to the file `.proot.l2s.a0001.0002` whose last four
//! digits are the link count. Every translated path that names a hard link is redirected to
//! the file, so `lstat`, `readlink` and `O_NOFOLLOW` see a regular file; only `unlinkat`,
//! `linkat` and `renameat*` work on the names themselves.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{symlink, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::arch::nr;
use crate::config::Config;
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::ext::fake_id0::{Meta, MetaPath};
use crate::mem;
use crate::syscall::{PathArg, Syscall};
use crate::tracee::Tracee;

/// Prefix of the hidden names. `libproot.so` was built with `USERLAND`, which uses this one
/// (plain PRoot uses `.l2s.`); `-H` hides it with the other `.proot` files.
pub const PREFIX: &[u8] = b".proot.l2s.";

const DELETED_SUFFIX: &[u8] = b" (deleted)";
/// `struct stat` (asm-generic, 64-bit): `st_nlink` is the `u32` after `st_dev`, `st_ino`, `st_mode`.
const STAT_NLINK_OFFSET: u64 = 20;
/// `struct statx`: `stx_nlink` follows `stx_mask`, `stx_blksize` and `stx_attributes`.
const STATX_NLINK_OFFSET: u64 = 16;

#[derive(Default, Clone, Debug)]
pub struct PerSyscall {
    /// Intermediate symlink of the hard link an `unlinkat`/`renameat*` removes; its count is
    /// decremented at exit if the syscall succeeded.
    released: Option<PathBuf>,
    /// Link count to report for a stat of a `.proot.l2s.` file.
    nlink: Option<u32>,
}

pub const TRAPPED: &[i64] = &[
    nr::LINKAT,
    nr::UNLINKAT,
    nr::RENAMEAT,
    nr::RENAMEAT2,
    nr::NEWFSTATAT,
    nr::STATX,
];

pub fn enter(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let cfg = &ctx.cfg;
    match sc.nr {
        nr::LINKAT => link(cfg, t, sc),
        nr::UNLINKAT => {
            if sc.args[2] & libc::AT_REMOVEDIR as u64 == 0 {
                remember_released(cfg, sc, 1, 1);
            }
            Ok(())
        }
        nr::RENAMEAT => {
            remember_released(cfg, sc, 1, 3);
            Ok(())
        }
        nr::RENAMEAT2 => {
            let keeps_target = (libc::RENAME_EXCHANGE | libc::RENAME_NOREPLACE) as u64;
            if sc.args[4] & keeps_target == 0 {
                remember_released(cfg, sc, 1, 3);
            }
            Ok(())
        }
        nr::EXECVE | nr::EXECVEAT => Ok(()),
        _ => {
            redirect(cfg, t, sc)?;
            if matches!(sc.nr, nr::NEWFSTATAT | nr::STATX) {
                let empty = sc.args[if sc.nr == nr::STATX { 2 } else { 3 }]
                    & libc::AT_EMPTY_PATH as u64
                    != 0;
                sc.ext.link2symlink.nlink = match sc.path(1) {
                    Some(p) => link_count(cfg, &p.host),
                    None if empty => fd_link_count(cfg, t.pid, sc.args[0] as i32),
                    None => None,
                };
                sc.need_exit |= sc.ext.link2symlink.nlink.is_some();
            }
            Ok(())
        }
    }
}

pub fn exit(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) {
    let cfg = &ctx.cfg;
    let ok = t.regs.ret() == 0;
    if let Some(intermediate) = sc.ext.link2symlink.released.take() {
        if ok {
            let _ = adjust_count(cfg, &intermediate, -1);
        }
    }
    if let Some(n) = sc.ext.link2symlink.nlink.take() {
        if ok {
            fix_nlink(t.pid, sc, n);
        }
    }
    // `fstat` already stops at exit for the fake-root owner, so it costs one `readlink` here.
    if sc.nr == nr::FSTAT && ok {
        if let Some(n) = fd_link_count(cfg, t.pid, sc.args[0] as i32) {
            let _ = mem::write_pod(t.pid, sc.args[1] + STAT_NLINK_OFFSET, &n);
        }
    }
}

/// Link count of the `.proot.l2s.` file open as `fd` in `pid`.
fn fd_link_count(cfg: &Config, pid: i32, fd: i32) -> Option<u32> {
    let mut proc = [0u8; 48];
    let len = {
        let mut w = &mut proc[..];
        write!(w, "/proc/{pid}/fd/{fd}").ok()?;
        48 - w.len()
    };
    let mut buf = [0u8; libc::PATH_MAX as usize];
    let target = readlink(&proc[..len], &mut buf)?;
    let path = Path::new(OsStr::from_bytes(target));
    link_count(cfg, path)
}

fn fix_nlink(pid: i32, sc: &Syscall, n: u32) {
    let addr = match sc.nr {
        nr::NEWFSTATAT => sc.args[2] + STAT_NLINK_OFFSET,
        _ => {
            let buf = sc.args[4];
            match mem::read_pod::<u32>(pid, buf) {
                Ok(mask) if mask & libc::STATX_NLINK != 0 => buf + STATX_NLINK_OFFSET,
                _ => return,
            }
        }
    };
    let _ = mem::write_pod(pid, addr, &n);
}

/// `linkat`: done by the tracer with renames and symlinks, the syscall is skipped.
fn link(cfg: &Config, t: &Tracee, sc: &mut Syscall) -> Result<()> {
    let (Some(old), Some(new)) = (sc.path(1).cloned(), sc.path(3).cloned()) else {
        return Ok(());
    };
    let follow = sc.args[4] & libc::AT_SYMLINK_FOLLOW as u64 != 0;
    match if follow {
        link_deleted_proc_fd(t, &old, &new.host)
    } else {
        None
    } {
        Some(r) => r?,
        None => {
            // `/proc/self/fd/N` of a named file: link that file.
            let named = proc_fd_path(t, old.host.as_os_str().as_bytes())
                .filter(|_| follow)
                .and_then(|proc| fs::read_link(proc).ok())
                .filter(|file| inside(cfg, file));
            make_link(cfg, named.as_deref().unwrap_or(&old.host), &new.host)?
        }
    }
    sc.skip(0);
    Ok(())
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
    let meta = fs::symlink_metadata(old)?;
    if meta.is_dir() {
        return Err(Errno::EPERM);
    }
    if fs::symlink_metadata(new).is_ok() {
        return Err(Errno::EEXIST);
    }
    let intermediate = match existing_intermediate(cfg, old, &meta) {
        Some(i) => {
            adjust_count(cfg, &i, 1)?;
            i
        }
        None => convert_first(old)?,
    };
    if let Err(e) = symlink(&intermediate, new) {
        let _ = adjust_count(cfg, &intermediate, -1);
        return Err(e.into());
    }
    Ok(())
}

/// The intermediate symlink when `old` already is a hard link: one of its names, or (when the
/// caller followed symlinks) the file itself.
fn existing_intermediate(cfg: &Config, old: &Path, meta: &fs::Metadata) -> Option<PathBuf> {
    if meta.file_type().is_symlink() {
        return l2s_target(cfg, old).filter(|i| l2s_file(cfg, i).is_some());
    }
    let bytes = old.as_os_str().as_bytes();
    let intermediate = PathBuf::from(OsStr::from_bytes(&bytes[..bytes.len().checked_sub(5)?]));
    (l2s_file(cfg, &intermediate)? == old).then_some(intermediate)
}

/// First link of `old`: moves it to `.proot.l2s.NAMEnnnn.0002` and turns `old` into a name.
fn convert_first(old: &Path) -> Result<PathBuf> {
    let name = old.file_name().ok_or(Errno::EPERM)?;
    let dir = match std::env::var_os("PROOT_L2S_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => old.parent().ok_or(Errno::EPERM)?.to_path_buf(),
    };
    let mut base = OsString::from(OsStr::from_bytes(PREFIX));
    base.push(name);
    let base = dir.join(base);
    let intermediate = (1..1000)
        .map(|n| with_suffix(&base, &format!("{n:04}")))
        .find(|p| fs::symlink_metadata(p).is_err())
        .ok_or(Errno(libc::EMLINK))?;
    let file = with_suffix(&intermediate, ".0002");

    fs::rename(old, &file)?;
    move_meta(old, &file);
    let linked = symlink(&file, &intermediate).and_then(|()| {
        symlink(&intermediate, old).inspect_err(|_| {
            let _ = fs::remove_file(&intermediate);
        })
    });
    if let Err(e) = linked {
        if fs::rename(&file, old).is_ok() {
            move_meta(&file, old);
        }
        return Err(e.into());
    }
    Ok(intermediate)
}

/// Adds `delta` to the link count kept in the name of the file `intermediate` points to.
/// At zero the file and the intermediate symlink are removed.
fn adjust_count(cfg: &Config, intermediate: &Path, delta: i32) -> Result<()> {
    let file = l2s_file(cfg, intermediate).ok_or(Errno::ENOENT)?;
    let count = atoi_tail(&file) + delta;
    if count <= 0 {
        fs::remove_file(intermediate)?;
        fs::remove_file(&file)?;
        remove_meta(&file);
        return Ok(());
    }
    let bytes = file.as_os_str().as_bytes();
    let mut renamed = bytes[..bytes.len().saturating_sub(4)].to_vec();
    renamed.extend_from_slice(format!("{count:04}").as_bytes());
    let renamed = PathBuf::from(OsString::from_vec(renamed));
    fs::rename(&file, &renamed)?;
    move_meta(&file, &renamed);
    fs::remove_file(intermediate)?;
    symlink(&renamed, intermediate)?;
    Ok(())
}

/// Records the intermediate of the hard link at path argument `index` when the syscall will
/// remove that name (`unlinkat`, the target of `renameat`), unless `from` names the same path.
fn remember_released(cfg: &Config, sc: &mut Syscall, from: usize, index: usize) {
    let Some(target) = sc.path(index) else { return };
    if index != from && sc.path(from).is_some_and(|p| p.host == target.host) {
        return;
    }
    let Some(intermediate) = l2s_target(cfg, &target.host).filter(|i| l2s_file(cfg, i).is_some())
    else {
        return;
    };
    sc.ext.link2symlink.released = Some(intermediate);
    sc.need_exit = true;
}

/// Points every path argument that names a hard link at the file itself.
fn redirect(cfg: &Config, t: &Tracee, sc: &mut Syscall) -> Result<()> {
    for i in 0..sc.paths.len() {
        let Some(file) = l2s_target(cfg, &sc.paths[i].host).and_then(|i| l2s_file(cfg, &i)) else {
            continue;
        };
        let addr = sc.push_cstr(t.pid, file.as_os_str().as_bytes())?;
        let index = sc.paths[i].index;
        sc.set_arg(index, addr);
        sc.paths[i].host = file;
    }
    Ok(())
}

/// The target of `path` when it is a symlink to a `.proot.l2s.` name the tracer could have
/// made. Called for every translated path, so the common case (not a symlink) allocates nothing.
fn l2s_target(cfg: &Config, path: &Path) -> Option<PathBuf> {
    let mut buf = [0u8; libc::PATH_MAX as usize];
    let target = Path::new(OsStr::from_bytes(readlink(
        path.as_os_str().as_bytes(),
        &mut buf,
    )?));
    trusted(cfg, target).then(|| target.to_path_buf())
}

/// The file an intermediate symlink points to: the intermediate's own path plus `.NNNN`.
/// Anything else is a guest symlink that only looks like one, and is not touched.
fn l2s_file(cfg: &Config, intermediate: &Path) -> Option<PathBuf> {
    let file = l2s_target(cfg, intermediate)?;
    let suffix = file
        .as_os_str()
        .as_bytes()
        .strip_prefix(intermediate.as_os_str().as_bytes())?;
    (suffix.len() == 5 && suffix[0] == b'.' && suffix[1..].iter().all(u8::is_ascii_digit))
        .then_some(file)
}

/// Whether `p` names a hidden link2symlink file whose directory really is inside the rootfs, a
/// bind's host directory or `PROOT_L2S_DIR`. Guest symlinks hold guest data, so their targets
/// are checked before the tracer renames or deletes what they name. Paths written by PRoot may
/// spell the rootfs differently (`/data/user/0` for `/data/data`), hence the real path of the
/// directory.
fn trusted(cfg: &Config, p: &Path) -> bool {
    if !has_prefix(p) || !p.is_absolute() {
        return false;
    }
    let Some(dir) = p.parent().and_then(|d| fs::canonicalize(d).ok()) else {
        return false;
    };
    inside(cfg, &dir)
        || std::env::var_os("PROOT_L2S_DIR")
            .filter(|d| !d.is_empty())
            .and_then(|d| fs::canonicalize(d).ok())
            .is_some_and(|d| dir.starts_with(d))
}

/// Whether host path `p` is in the rootfs or below a bind's host side (both canonical).
pub(crate) fn inside(cfg: &Config, p: &Path) -> bool {
    p.starts_with(&cfg.rootfs) || cfg.binds.iter().any(|b| p.starts_with(&b.host))
}

/// `readlink(2)` without allocating.
fn readlink<'a>(path: &[u8], buf: &'a mut [u8; libc::PATH_MAX as usize]) -> Option<&'a [u8]> {
    let mut c_path = [0u8; libc::PATH_MAX as usize + 1];
    if path.len() >= c_path.len() {
        return None;
    }
    c_path[..path.len()].copy_from_slice(path);
    let n = unsafe { libc::readlink(c_path.as_ptr().cast(), buf.as_mut_ptr().cast(), buf.len()) };
    if n <= 0 || n as usize >= buf.len() {
        return None;
    }
    Some(&buf[..n as usize])
}

/// Link count to report for `host` when it is a `.proot.l2s.` file or intermediate.
fn link_count(cfg: &Config, host: &Path) -> Option<u32> {
    if !has_prefix(host) {
        return None;
    }
    let file = l2s_file(cfg, host).unwrap_or_else(|| host.to_path_buf());
    u32::try_from(atoi_tail(&file)).ok().filter(|&n| n > 0)
}

fn has_prefix(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n.as_bytes().starts_with(PREFIX))
}

/// `atoi()` of the last four bytes, like PRoot reads the count.
fn atoi_tail(path: &Path) -> i32 {
    let bytes = path.as_os_str().as_bytes();
    let tail = &bytes[bytes.len().saturating_sub(4)..];
    tail.iter()
        .take_while(|c| c.is_ascii_digit())
        .fold(0, |n, c| n * 10 + (c - b'0') as i32)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// The fake-root meta file follows the file through the renames of its link count, as PRoot's
/// does.
fn move_meta(from: &Path, to: &Path) {
    if let (Some(from), Some(to)) = (MetaPath::of(from), MetaPath::of(to)) {
        from.rename_to(&to);
    }
}

fn remove_meta(path: &Path) {
    if let Some(meta) = MetaPath::of(path) {
        meta.remove();
    }
}
