//! `CAP_DAC_OVERRIDE` for fake root: a path syscall of a root process that failed with `EACCES`
//! because the real user lacks a permission (a `0000` `/etc/shadow` from a rootfs tarball, a
//! read-only directory) is run again once the real owner bits of the files involved were added.
//! They are put back as soon as the retried syscall ran. PRoot does the same on every path
//! lookup; doing it only after a failure costs nothing when permissions are fine.

use std::path::{Path, PathBuf};

use super::{host_chmod, host_lstat, in_rootfs, is_type};
use crate::arch::nr;
use crate::ctx::Ctx;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

#[derive(Clone, Debug, Default)]
pub struct Pending {
    /// Host paths and the modes to put back, in the order they were changed.
    restore: Vec<(PathBuf, u32)>,
    /// The retried syscall has entered.
    entered: bool,
}

/// At every enter: a retried syscall that was skipped never reached its exit, so the modes are
/// put back at the enter of the syscall after it.
pub fn on_enter(t: &mut Tracee) {
    let p = &mut t.ext.fake_id0.dac;
    if p.restore.is_empty() {
        return;
    }
    if p.entered {
        restore(p);
    } else {
        p.entered = true;
    }
}

/// At every exit: puts the modes back. Returns whether this was the retried syscall.
pub fn on_exit(t: &mut Tracee) -> bool {
    let p = &mut t.ext.fake_id0.dac;
    if p.restore.is_empty() {
        return false;
    }
    restore(p);
    true
}

fn restore(p: &mut Pending) {
    for (path, mode) in p.restore.drain(..).rev() {
        host_chmod(&path, mode);
    }
    p.entered = false;
}

/// `sc` failed with `EACCES`: if the caller is root and adding owner permissions to the files
/// involved changes anything, make the tracee run it again.
pub fn retry(ctx: &Ctx, t: &mut Tracee, sc: &Syscall) {
    if t.ext.fake_id0.cred.uid.fs != 0
        || sc.paths.is_empty()
        || matches!(sc.nr, nr::EXECVE | nr::EXECVEAT)
    {
        return;
    }
    let mut restore = Vec::new();
    for p in &sc.paths {
        if in_rootfs(ctx, &p.host) {
            open_up(&ctx.cfg.rootfs, &p.host, &mut restore);
        }
    }
    if restore.is_empty() {
        return;
    }
    t.ext.fake_id0.dac = Pending {
        restore,
        entered: false,
    };
    t.regs.x[0] = sc.args[0];
    t.regs.x[1..6].copy_from_slice(&sc.args[1..6]);
    t.regs.x[8] = sc.nr as u64;
    t.regs.pc -= 4;
}

/// Adds `u+rwx` to the directories from `rootfs` down to `host`, and `u+rw` (`u+rwx` for a
/// directory) to `host` itself, recording the old modes.
fn open_up(rootfs: &Path, host: &Path, restore: &mut Vec<(PathBuf, u32)>) {
    let mut dirs: Vec<&Path> = host
        .ancestors()
        .skip(1)
        .take_while(|d| d.starts_with(rootfs))
        .collect();
    dirs.reverse();
    for dir in dirs {
        add_bits(dir, 0o700, restore);
    }
    add_bits(host, 0o600, restore);
}

fn add_bits(path: &Path, bits: u32, restore: &mut Vec<(PathBuf, u32)>) {
    let Some(st) = host_lstat(path) else { return };
    if is_type(st.st_mode, libc::S_IFLNK) {
        return;
    }
    let bits = if is_type(st.st_mode, libc::S_IFDIR) {
        0o700
    } else {
        bits
    };
    let mode = st.st_mode & 0o7777;
    if mode & bits == bits || restore.iter().any(|(p, _)| p == path) {
        return;
    }
    if host_chmod(path, mode | bits) {
        restore.push((path.to_path_buf(), mode));
    }
}
