//! What the guest sees of owners and modes (`stat` family) and of its own ids after `execve`
//! (set-user-id programs, `AT_UID`... in the auxiliary vector).

use super::{fd_host_path, in_rootfs, target, Meta, MetaPath, PerSyscall};
use crate::arch::nr;
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::ext::{camera, controller, link2symlink};
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

/// `struct stat` (asm-generic): `st_mode`, `st_nlink`, `st_uid`, `st_gid` start here.
const STAT_MODE: u64 = 16;
const STAT_RDEV: u64 = 32;
/// `struct statx`: `stx_mask` at 0, `stx_nlink` at 16, `stx_uid` at 20, `stx_gid` at 24,
/// `stx_mode` (u16) at 28, `stx_rdev_major` and `stx_rdev_minor` here.
const STATX_RDEV: u64 = 128;
const STATX_TYPE_MODE: u32 = 0x3;
const STATX_UID: u32 = 0x8;
const STATX_GID: u32 = 0x10;

const S_IFMT: u32 = libc::S_IFMT;
const SPECIAL: u32 = 0o7000;

/// `newfstatat`, `fstat`, `statx` succeeded: show the number of hard links, and the meta file's
/// owner and mode, or the caller's saved ids in place of the real user's.
pub fn exit_stat(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall, ret: i64) {
    if ret != 0 {
        return;
    }
    let statx = sc.nr == nr::STATX;
    let addr = match sc.nr {
        nr::FSTAT => sc.args[1],
        nr::STATX => sc.args[4],
        _ => sc.args[2],
    };
    let (base, mut buf) = if statx {
        (addr, [0u8; 32])
    } else {
        (addr + STAT_MODE, [0u8; 32])
    };
    let len = if statx { 32 } else { 16 };
    if mem::read(t.pid, base, &mut buf[..len]).is_err() {
        return;
    }
    let (mut mode, mut uid, mut gid, mask) = if statx {
        (
            u16::from_ne_bytes([buf[28], buf[29]]) as u32,
            u32_at(&buf, 20),
            u32_at(&buf, 24),
            u32_at(&buf, 0),
        )
    } else {
        (
            u32_at(&buf, 0),
            u32_at(&buf, 8),
            u32_at(&buf, 12),
            STATX_TYPE_MODE | STATX_UID | STATX_GID,
        )
    };
    let g = &ctx.ext.fake_id0;
    // Only the real user's files can have meta files or need their owner hidden.
    if uid != g.real_uid && gid != g.real_gid {
        return;
    }
    let host = if sc.nr == nr::FSTAT {
        fd_host_path(t, sc.args[0] as i32)
    } else {
        target(t, sc, Some(1), 0)
    };
    let device = |h| camera::number_of(&ctx.cfg, h).or_else(|| controller::number_of(&ctx.cfg, h));
    if let Some((major, minor)) = host.as_deref().and_then(device) {
        mode = libc::S_IFCHR | 0o660;
        let _ = if statx {
            mem::write_pod(t.pid, addr + STATX_RDEV, &[major, minor])
        } else {
            let device = libc::makedev(major, minor);
            mem::write_pod(t.pid, addr + STAT_RDEV, &device)
        };
    }
    let host = host.filter(|h| in_rootfs(ctx, h));
    if let Some(links) = host.as_ref().and_then(|h| link2symlink::count(&ctx.cfg, h)) {
        let offset = if statx { 16 } else { 4 };
        buf[offset..offset + 4].copy_from_slice(&links.to_ne_bytes());
    }
    let meta = host.and_then(|h| MetaPath::of(&h)).and_then(|m| m.read());
    let cred = &t.ext.fake_id0.cred;
    let g = &ctx.ext.fake_id0;
    match meta {
        Some(m) => {
            mode = m.mode | (mode & (S_IFMT | SPECIAL));
            uid = m.uid;
            gid = m.gid;
        }
        None => {
            if uid == g.real_uid {
                uid = cred.uid.s;
            }
            if gid == g.real_gid {
                gid = cred.gid.s;
            }
        }
    }
    if statx {
        if mask & STATX_TYPE_MODE != 0 {
            buf[28..30].copy_from_slice(&(mode as u16).to_ne_bytes());
        }
        if mask & STATX_UID != 0 {
            buf[20..24].copy_from_slice(&uid.to_ne_bytes());
        }
        if mask & STATX_GID != 0 {
            buf[24..28].copy_from_slice(&gid.to_ne_bytes());
        }
    } else {
        buf[0..4].copy_from_slice(&mode.to_ne_bytes());
        buf[8..12].copy_from_slice(&uid.to_ne_bytes());
        buf[12..16].copy_from_slice(&gid.to_ne_bytes());
    }
    let _ = mem::write(t.pid, base, &buf[..len]);
}

fn u32_at(b: &[u8], off: usize) -> u32 {
    u32::from_ne_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

/// The ids a successful exec gives: the owner of a set-user/group-id program.
#[derive(Clone, Copy, Debug, Default)]
pub struct ExecIds {
    uid: Option<u32>,
    gid: Option<u32>,
}

/// `execve`, `execveat`: refuse programs the meta file says the caller can't execute, and note
/// the set-id bits of the program that runs (a script's interpreter, not the script).
pub fn enter_exec(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let index = if sc.nr == nr::EXECVE { 0 } else { 1 };
    if let Some(meta) = sc
        .path(index)
        .filter(|p| in_rootfs(ctx, &p.host))
        .and_then(|p| MetaPath::of(&p.host)?.read())
    {
        if !t.ext.fake_id0.cred.permits(true, &meta, false, 1) {
            return Err(Errno::EACCES);
        }
    }
    let program = t
        .exec
        .as_ref()
        .map(|p| p.program.host.as_path())
        .filter(|h| in_rootfs(ctx, h));
    let ids = match program {
        Some(host) => match MetaPath::of(host).and_then(|m| m.read()) {
            Some(meta) => set_ids(&meta),
            None => std::fs::metadata(host).map_or(ExecIds::default(), |md| {
                use std::os::unix::fs::MetadataExt;
                set_ids(&Meta {
                    mode: md.mode() & 0o7777,
                    uid: 0,
                    gid: 0,
                })
            }),
        },
        None => ExecIds::default(),
    };
    sc.ext.fake_id0 = PerSyscall::Exec(ids);
    sc.need_exit = true;
    Ok(())
}

fn set_ids(meta: &Meta) -> ExecIds {
    ExecIds {
        uid: (meta.mode & libc::S_ISUID != 0).then_some(meta.uid),
        gid: (meta.mode & (libc::S_ISGID | libc::S_IXGRP) == (libc::S_ISGID | libc::S_IXGRP))
            .then_some(meta.gid),
    }
}

/// After a successful exec: apply set-id bits, copy the effective ids to the saved ones
/// (execve(2)), and make the auxiliary vector agree with the fake ids.
pub fn exit_exec(ctx: &mut Ctx, t: &mut Tracee, ids: ExecIds, ret: i64) {
    let _ = ctx;
    // On success the core already put the load script's address in x0.
    if ret < 0 {
        return;
    }
    let cred = &mut t.ext.fake_id0.cred;
    if let Some(uid) = ids.uid {
        cred.uid.e = uid;
        cred.uid.fs = uid;
    }
    if let Some(gid) = ids.gid {
        cred.gid.e = gid;
        cred.gid.fs = gid;
    }
    cred.uid.s = cred.uid.e;
    cred.gid.s = cred.gid.e;
    let values = [
        (libc::AT_UID, cred.uid.r),
        (libc::AT_EUID, cred.uid.e),
        (libc::AT_GID, cred.gid.r),
        (libc::AT_EGID, cred.gid.e),
    ];
    if let Some(sp) = start_stack(t.pid) {
        let _ = fix_auxv(t.pid, sp, &values);
    }
}

/// Where the new program's `argc` is. The core already moved `sp` to the load script, so ask
/// the kernel (`startstack` in `/proc/<pid>/stat`).
fn start_stack(pid: i32) -> Option<u64> {
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    let after_comm = &stat[stat.iter().rposition(|&b| b == b')')? + 1..];
    let field = std::str::from_utf8(after_comm)
        .ok()?
        .split_ascii_whitespace()
        .nth(25)?;
    field.parse().ok()
}

/// Rewrites the auxv entries in `values` in the initial stack at `sp`
/// (`argc, argv..., NULL, envp..., NULL, auxv...`).
fn fix_auxv(pid: i32, sp: u64, values: &[(libc::c_ulong, u32)]) -> Result<()> {
    let mut words = Words {
        pid,
        addr: sp,
        buf: [0; 64],
        pos: 64,
    };
    let argc = words.next()?;
    for _ in 0..=argc {
        words.next()?;
    }
    while words.next()? != 0 {}
    loop {
        let at = words.addr;
        let (key, _) = (words.next()?, words.next()?);
        if key == libc::AT_NULL {
            return Ok(());
        }
        if let Some(&(_, v)) = values.iter().find(|(k, _)| *k == key) {
            mem::write_pod(pid, at + 8, &(v as u64))?;
        }
    }
}

/// Reads guest words in blocks of 64.
struct Words {
    pid: i32,
    /// Address of the next word.
    addr: u64,
    buf: [u64; 64],
    pos: usize,
}

impl Words {
    fn next(&mut self) -> Result<u64> {
        if self.pos == self.buf.len() {
            let bytes =
                unsafe { std::slice::from_raw_parts_mut(self.buf.as_mut_ptr().cast::<u8>(), 512) };
            // The stack may end within the block: fall back to one word.
            if mem::read(self.pid, self.addr, bytes).is_err() {
                self.buf[63] = mem::read_pod::<u64>(self.pid, self.addr)?;
                self.pos = 63;
            } else {
                self.pos = 0;
            }
        }
        let v = self.buf[self.pos];
        self.pos += 1;
        self.addr += 8;
        Ok(v)
    }
}
