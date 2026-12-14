//! `-H`: `getdents64` results never show the tracer's own files (`.proot-meta-file.*`,
//! `.proot.l2s.*`), so wildcards and archivers leave them alone. Hard-link names (symlinks to
//! `.proot.l2s.*`) are reported as regular files, as `lstat` shows them, for `find -type f`.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::arch::nr;
use crate::ctx::Ctx;
use crate::ext::fake_id0::fd_host_path;
use crate::ext::link2symlink;
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

pub const TRAPPED: &[i64] = &[nr::GETDENTS64];

/// Names starting with this are hidden (PRoot's `HIDDEN_PREFIX`).
const PREFIX: &[u8] = b".proot";
/// `struct linux_dirent64`: `d_reclen` (u16) at 16, `d_type` at 18, `d_name` at 19.
const RECLEN: usize = 16;
const TYPE: usize = 18;
const NAME: usize = 19;
const DT_REG: u8 = 8;
const DT_LNK: u8 = 10;

/// `getdents64` has no path to translate, so ask for its exit stop.
pub fn enter(sc: &mut Syscall) {
    if sc.nr == nr::GETDENTS64 {
        sc.need_exit = true;
    }
}

pub fn exit(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) {
    if sc.nr != nr::GETDENTS64 {
        return;
    }
    let ret = t.regs.ret();
    if ret <= 0 {
        return;
    }
    let mut buf = vec![0u8; ret as usize];
    if mem::read(t.pid, sc.args[1], &mut buf).is_err() {
        return;
    }
    let hidden = has_hidden(&buf);
    if !hidden && !entries(&buf).any(|(pos, _)| buf[pos + TYPE] == DT_LNK) {
        return;
    }
    // The rootfs and binds of the guest's own files, not the kernel's.
    let ours = |p: &std::path::PathBuf| {
        link2symlink::inside(&ctx.cfg, p) && !p.starts_with("/proc") && !p.starts_with("/sys")
    };
    let Some(dir) = fd_host_path(t, sc.args[0] as i32).filter(ours) else {
        return;
    };
    let retyped = retype_hard_links(&dir, &mut buf);
    let len = if hidden {
        remove_hidden(&mut buf)
    } else {
        buf.len()
    };
    if len > 0 {
        if (hidden || retyped) && mem::write(t.pid, sc.args[1], &buf[..len]).is_ok() {
            sc.result = Some(len as i64);
        }
        return;
    }
    // Only hidden entries in this batch: returning 0 would mean the end of the directory, so
    // the tracee runs getdents64 again for the next batch.
    t.regs.x[0] = sc.args[0];
    t.regs.x[1..6].copy_from_slice(&sc.args[1..6]);
    t.regs.x[8] = sc.nr as u64;
    t.regs.pc -= 4;
}

fn entries(buf: &[u8]) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut pos = 0;
    std::iter::from_fn(move || {
        if pos + NAME > buf.len() {
            return None;
        }
        let len = u16::from_ne_bytes([buf[pos + RECLEN], buf[pos + RECLEN + 1]]) as usize;
        if len < NAME || pos + len > buf.len() {
            return None;
        }
        let e = (pos, len);
        pos += len;
        Some(e)
    })
}

fn hidden(buf: &[u8], (pos, len): (usize, usize)) -> bool {
    buf[pos + NAME..pos + len].starts_with(PREFIX)
}

/// Turns the `DT_LNK` entries that are hard-link names into `DT_REG`; whether any was.
fn retype_hard_links(dir: &Path, buf: &mut [u8]) -> bool {
    let links: Vec<(usize, usize)> = entries(buf)
        .filter(|&(pos, _)| buf[pos + TYPE] == DT_LNK)
        .collect();
    let mut any = false;
    for (pos, len) in links {
        let name = &buf[pos + NAME..pos + len];
        let name = &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())];
        let target = std::fs::read_link(dir.join(OsStr::from_bytes(name)));
        if target.is_ok_and(|t| {
            t.file_name()
                .is_some_and(|n| n.as_bytes().starts_with(link2symlink::PREFIX))
        }) {
            buf[pos + TYPE] = DT_REG;
            any = true;
        }
    }
    any
}

fn has_hidden(buf: &[u8]) -> bool {
    entries(buf).any(|e| hidden(buf, e))
}

/// Compacts `buf` to the visible entries; returns their total length.
fn remove_hidden(buf: &mut [u8]) -> usize {
    let keep: Vec<(usize, usize)> = entries(buf).filter(|&e| !hidden(buf, e)).collect();
    let mut out = 0;
    for (pos, len) in keep {
        buf.copy_within(pos..pos + len, out);
        out += len;
    }
    out
}
