//! Guest/host path translation.
//!
//! A guest path is canonicalised in the guest's view (symlinks inside the rootfs hold guest
//! paths, `..` never climbs above the guest `/`, binds are mount points), then mapped to the host:
//! the last bind whose guest path is a prefix wins, else the rootfs.
//!
//! `/proc` needs care because the tracer reads it on the guest's behalf: `/proc/self` and
//! `/proc/thread-self` mean the tracee, not the tracer, and the magic links
//! `/proc/<pid>/{cwd,root,exe,fd/N}` point at host paths that must be detranslated before they
//! are followed. `/proc/<pid>/exe` names the guest program, not the loader.

mod binding;
mod canon;
mod fs;
mod proc;
pub mod socket;

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use crate::config::{Bind, Config};
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::ext::namespaces;
use crate::tracee::Tracee;

pub use binding::under;
use canon::{Canon, Scope};
pub use canon::{
    RESOLVE_BENEATH, RESOLVE_IN_ROOT, RESOLVE_NO_MAGICLINKS, RESOLVE_NO_SYMLINKS, RESOLVE_NO_XDEV,
};
pub use socket::sweep as sweep_sockets;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Follow {
    /// Resolve a symlink in the last component (`stat`, `open` without `O_NOFOLLOW`...).
    Yes,
    /// Keep the last component as is (`lstat`, `readlink`...), except a symlink followed by `/`.
    No,
    /// Keep the last component as is even when followed by `/`, which stays: the syscall acts on
    /// the name in its parent (`unlink`, `rmdir`, `mkdir`, `rename`, `symlink` linkpath...), and
    /// the kernel refuses a symlink there with its own `ENOTDIR` or `EEXIST`.
    Parent,
}

fn path_buf(v: Vec<u8>) -> PathBuf {
    PathBuf::from(OsString::from_vec(v))
}

/// Guest working directory of `t` (from `/proc/<pid>/cwd`, detranslated).
pub fn guest_cwd(ctx: &Ctx, t: &Tracee) -> Result<PathBuf> {
    guest_cwd_bytes(ctx.cfg_of(t), t.pid).map(path_buf)
}

fn guest_cwd_bytes(cfg: &Config, pid: i32) -> Result<Vec<u8>> {
    proc_dir_link(cfg, &format!("/proc/{pid}/cwd")).map_err(|e| {
        if e == Errno::ENOTDIR {
            Errno::ENOENT
        } else {
            e
        }
    })
}

/// Guest path of the directory open as `dirfd` in `t` (`AT_FDCWD` gives the cwd).
pub fn guest_dirfd(ctx: &Ctx, t: &Tracee, dirfd: i32) -> Result<PathBuf> {
    guest_dirfd_bytes(ctx.cfg_of(t), t, dirfd).map(path_buf)
}

fn guest_dirfd_bytes(cfg: &Config, t: &Tracee, dirfd: i32) -> Result<Vec<u8>> {
    if dirfd == libc::AT_FDCWD {
        return guest_cwd_bytes(cfg, t.pid);
    }
    if dirfd < 0 {
        return Err(Errno::EBADF);
    }
    if let Some((guest, _)) = namespaces::opened(t, dirfd) {
        return Ok(guest.as_os_str().as_bytes().to_vec());
    }
    proc_dir_link(cfg, &format!("/proc/{}/fd/{dirfd}", t.pid))
}

/// Guest view of a `/proc/<pid>/{cwd,fd/N}` link that should name a directory.
fn proc_dir_link(cfg: &Config, link: &str) -> Result<Vec<u8>> {
    let host = fs::read_link(link.as_bytes()).map_err(|_| Errno::EBADF)?;
    if !host.starts_with(b"/") {
        return Err(Errno::ENOTDIR);
    }
    if host.ends_with(b" (deleted)")
        && fs::stat(link.as_bytes()).map_or(true, |st| st.st_nlink == 0)
    {
        return Err(Errno::ENOENT);
    }
    binding::to_guest(cfg, &host).ok_or(Errno::ENOENT)
}

/// Canonical absolute guest path for `path` as `t` names it relative to `dirfd`, and its host path.
/// An empty `path` is `ENOENT` (callers handle `AT_EMPTY_PATH` themselves).
///
/// A trailing `/` or `/.` in `path` is kept (the kernel checks the target is a directory), and a
/// final symlink followed by `/` is resolved with [`Follow::No`] (not [`Follow::Parent`]). `/proc/<pid>/fd/N` stays
/// as is when final: the kernel follows it. The host path of a hard link is the one of its file,
/// except with [`Follow::Parent`].
pub fn translate(
    ctx: &Ctx,
    t: &Tracee,
    dirfd: i32,
    path: &Path,
    follow: Follow,
) -> Result<(PathBuf, PathBuf)> {
    translate_resolve(ctx, t, dirfd, path, follow, 0)
}

/// [`translate`] with the `openat2` `RESOLVE_*` flags in `resolve`, emulated in the guest's
/// view: `RESOLVE_BENEATH` and `RESOLVE_IN_ROOT` scope the lookup to `dirfd`, `RESOLVE_NO_XDEV`
/// treats binds as mount points, `RESOLVE_NO_SYMLINKS` and `RESOLVE_NO_MAGICLINKS` refuse links.
pub fn translate_resolve(
    ctx: &Ctx,
    t: &Tracee,
    dirfd: i32,
    path: &Path,
    follow: Follow,
    resolve: u64,
) -> Result<(PathBuf, PathBuf)> {
    let user = path.as_os_str().as_bytes();
    if user.is_empty() {
        return Err(Errno::ENOENT);
    }
    if user.len() >= libc::PATH_MAX as usize {
        return Err(Errno::ENAMETOOLONG);
    }
    let scoped = resolve & (RESOLVE_BENEATH | RESOLVE_IN_ROOT) != 0;
    let mut cfg = ctx.cfg_of(t);
    let mut out = if user.starts_with(b"/") && !scoped {
        Vec::with_capacity(user.len() + 16)
    } else {
        match guest_dirfd_bytes(cfg, t, dirfd) {
            // It was opened before a `chroot`.
            Err(Errno::ENOENT) if t.root.is_some() && dirfd != libc::AT_FDCWD => {
                cfg = &ctx.cfg;
                guest_dirfd_bytes(cfg, t, dirfd)?
            }
            folder => folder?,
        }
    };
    let scope = scoped.then(|| Scope {
        root: out.clone(),
        beneath: resolve & RESOLVE_BENEATH != 0,
    });
    let flags = RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS | RESOLVE_NO_XDEV;
    let canon = Canon {
        cfg,
        proc: Some((ctx, t)),
        resolve: resolve & flags,
        scope,
    };
    let file = canon.run(&mut out, user, follow)?;
    let host = file.unwrap_or_else(|| namespaces::stand_in(binding::to_host(cfg, &out)));
    if host.len() >= libc::PATH_MAX as usize {
        return Err(Errno::ENAMETOOLONG);
    }
    Ok((path_buf(out), path_buf(host)))
}

/// Index in `cfg.binds` of the mount `guest` is on, `None` for the rootfs.
pub fn bind_index(cfg: &Config, guest: &Path) -> Option<usize> {
    binding::bind_index(cfg, guest.as_os_str().as_bytes())
}

/// Host path for a canonical guest path.
pub fn to_host(cfg: &Config, guest: &Path) -> PathBuf {
    path_buf(binding::to_host(cfg, guest.as_os_str().as_bytes()))
}

/// Guest path for a host path, or `None` when the host path is outside the rootfs and every bind
/// (the guest then sees it unchanged).
pub fn to_guest(cfg: &Config, host: &Path) -> Option<PathBuf> {
    binding::to_guest(cfg, host.as_os_str().as_bytes()).map(path_buf)
}

/// What `readlink` of canonical guest path `guest` returns when the tracer emulates it:
/// `/proc/self`, `/proc/thread-self` and `/proc/<pid>/{exe,cwd,root}` of traced processes.
pub fn emulated_link(ctx: &Ctx, t: &Tracee, guest: &Path) -> Result<Option<Vec<u8>>> {
    proc::emulated_link(ctx, t, guest.as_os_str().as_bytes())
}

/// Guest view of `target`, the content of the symlink at host path `referrer`, or `None` when
/// the guest sees it unchanged.
pub fn detranslate_link(cfg: &Config, referrer: &Path, target: &[u8]) -> Option<Vec<u8>> {
    binding::detranslate_link(cfg, referrer.as_os_str().as_bytes(), target)
}

/// Content of the host symlink `path`.
pub fn read_link(path: &Path) -> Result<Vec<u8>> {
    fs::read_link(path.as_os_str().as_bytes())
}

/// Prepares the binds before the first guest process starts: resolves guest symlinks in each
/// bind's guest path (PRoot canonicalises them too, so `-b X:/var/run/y` lands in `/run/y`), and
/// creates missing mount points whose parent directory is in the rootfs so they show up in
/// directory listings. Mount points that can't be created still resolve.
pub fn init(cfg: &mut Config) {
    for mut b in std::mem::take(&mut cfg.binds) {
        b.guest = canonical_bind_guest(cfg, &b.guest);
        let len = b.guest.as_os_str().len();
        let shorter = |o: &Bind| o.guest.as_os_str().len() <= len;
        cfg.binds.insert(cfg.binds.partition_point(shorter), b);
    }
    for b in &cfg.binds {
        create_mount_point(cfg, b);
    }
}

fn canonical_bind_guest(cfg: &Config, guest: &Path) -> PathBuf {
    let canon = Canon {
        cfg,
        proc: None,
        resolve: 0,
        scope: None,
    };
    let mut out = b"/".to_vec();
    if canon
        .run(&mut out, guest.as_os_str().as_bytes(), Follow::No)
        .is_err()
    {
        return guest.to_path_buf();
    }
    while out.len() > 1 && (out.ends_with(b"/") || out.ends_with(b"/.")) {
        let cut = if out.ends_with(b"/") { 1 } else { 2 };
        out.truncate((out.len() - cut).max(1));
    }
    path_buf(out)
}

fn create_mount_point(cfg: &Config, b: &Bind) {
    let guest = b.guest.as_os_str().as_bytes();
    let Some(slash) = guest.iter().rposition(|&c| c == b'/') else {
        return;
    };
    if slash + 1 == guest.len() {
        return;
    }
    let parent = binding::to_host(cfg, &guest[..slash.max(1)]);
    if under(cfg.rootfs.as_os_str().as_bytes(), &parent).is_none() {
        return;
    }
    let mut target = parent;
    target.extend_from_slice(&guest[slash..]);
    if fs::lstat_type(&target).is_ok() {
        return;
    }
    let host_is_dir = match fs::stat(b.host.as_os_str().as_bytes()) {
        Ok(st) => st.st_mode & libc::S_IFMT == libc::S_IFDIR,
        Err(error) => error == Errno::EACCES,
    };
    let _ = if host_is_dir {
        fs::mkdir(&target, 0o755)
    } else {
        fs::create_file(&target, 0o644)
    };
}

/// Removes the trailing `/` or `/.` canonicalisation keeps.
pub fn chop_finality(p: &Path) -> &Path {
    let b = p.as_os_str().as_bytes();
    let b = b
        .strip_suffix(b"/.")
        .or_else(|| b.strip_suffix(b"/"))
        .filter(|b| !b.is_empty())
        .unwrap_or(b);
    Path::new(std::ffi::OsStr::from_bytes(b))
}
