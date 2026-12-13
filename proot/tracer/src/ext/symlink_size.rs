//! `-L`: `lstat` on a symlink reports `st_size` = length of its (guest) target, not of the host
//! path the tracer may have stored (link2symlink links point at host paths inside the rootfs).

use std::os::unix::ffi::OsStrExt;

use crate::arch::nr;
use crate::ctx::Ctx;
use crate::mem;
use crate::path;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

pub const TRAPPED: &[i64] = &[nr::NEWFSTATAT, nr::STATX];

/// `struct stat`: `st_mode` at 16, `st_size` at 48. `struct statx`: `stx_mode` (u16) at 28,
/// `stx_size` at 40.
const STAT_MODE: u64 = 16;
const STAT_SIZE: u64 = 48;
const STATX_MODE: u64 = 28;
const STATX_SIZE_OFF: u64 = 40;
const STATX_SIZE: u32 = 0x200;

pub fn exit(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) {
    if t.regs.ret() != 0 {
        return;
    }
    let (flags, buf, mode_off, size_off) = match sc.nr {
        nr::NEWFSTATAT => (sc.args[3], sc.args[2], STAT_MODE, STAT_SIZE),
        nr::STATX if sc.args[3] as u32 & STATX_SIZE != 0 => {
            (sc.args[2], sc.args[4], STATX_MODE, STATX_SIZE_OFF)
        }
        _ => return,
    };
    if flags & libc::AT_SYMLINK_NOFOLLOW as u64 == 0 {
        return;
    }
    let Ok(mode) = mem::read_pod::<u16>(t.pid, buf + mode_off) else {
        return;
    };
    if mode as u32 & libc::S_IFMT != libc::S_IFLNK {
        return;
    }
    let Some(link) = sc.path(1) else { return };
    let Ok(target) = std::fs::read_link(&link.host) else {
        return;
    };
    if !target.starts_with(&ctx.cfg.rootfs) {
        return;
    }
    let Some(guest) = path::to_guest(ctx.cfg_of(t), &target) else {
        return;
    };
    let _ = mem::write_pod(
        t.pid,
        buf + size_off,
        &(guest.as_os_str().as_bytes().len() as u64),
    );
}
