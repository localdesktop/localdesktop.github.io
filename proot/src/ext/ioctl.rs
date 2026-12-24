//! `ioctl` requests that need rewriting (terminal `TCSETS*`/`TCGETS2`, `FICLONE`, buffers
//! in shared memory). The seccomp filter traps only these request numbers, and those that go to
//! [`crate::fast::msm`].
//!
//! Android's SELinux policy only lets apps use a short list of tty ioctls: `TCSETSF` and the
//! `termios2` family are refused, so they become their plain `TCSETS*`/`TCGETS` equivalents
//! (`TCGETS2` then gets its speed fields filled from `c_cflag`). `FICLONE` is refused with
//! `EACCES`, which makes `cp --reflink=auto` fail instead of falling back to a copy; it becomes
//! `EOPNOTSUPP`. Plain Linux allows all of them, so nothing is trapped there.
//!
//! `/dev/udmabuf` makes buffers that devices understand from shared memory, for drivers that draw
//! with the CPU. No device sees these, so whoever binds any other file there gets the memory
//! itself. That is also what tells when a picture in it is done: Mesa finishes it before it
//! exports that.

use std::os::unix::ffi::OsStrExt;

use crate::ctx::Ctx;
use crate::errno::Result;
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

pub const TRAPPED: &[i64] = &[];

const TCGETS: u32 = 0x5401;
const TCSETS: u32 = 0x5402;
const TCSETSW: u32 = 0x5403;
const TCSETSF: u32 = 0x5404;
const TCGETS2: u32 = 0x802c_542a;
const TCSETS2: u32 = 0x402c_542b;
const TCSETSW2: u32 = 0x402c_542c;
const TCSETSF2: u32 = 0x402c_542d;
const FICLONE: u32 = 0x4004_9409;

const UDMABUF_CREATE: u32 = 0x4018_7542;
const DMA_BUF_IOCTL_EXPORT_SYNC_FILE: u32 = 0xc008_6202;

const REQUESTS: &[u32] = &[
    TCSETSF,
    TCGETS2,
    TCSETS2,
    TCSETSW2,
    TCSETSF2,
    FICLONE,
    UDMABUF_CREATE,
    DMA_BUF_IOCTL_EXPORT_SYNC_FILE,
];

/// The `ioctl` request numbers the seccomp filter traps.
pub fn trapped_requests() -> &'static [u32] {
    if cfg!(target_os = "android") {
        REQUESTS
    } else {
        &[]
    }
}

pub fn enter(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let _ = ctx;
    if sc.nr != crate::arch::nr::IOCTL || !trapped_requests().contains(&(sc.args[1] as u32)) {
        return Ok(());
    }
    let new = match sc.args[1] as u32 {
        UDMABUF_CREATE => {
            let memory = mem::read_pod::<u32>(t.pid, sc.args[2])?;
            duplicate(sc, memory as u64);
            return Ok(());
        }
        DMA_BUF_IOCTL_EXPORT_SYNC_FILE => {
            let link = std::fs::read_link(format!("/proc/{}/fd/{}", t.pid, sc.args[0] as i32));
            if link.is_ok_and(|it| it.as_os_str().as_bytes().starts_with(b"/memfd:")) {
                duplicate(sc, sc.args[0]);
                sc.need_exit = true;
            }
            return Ok(());
        }
        TCSETSF | TCSETS2 | TCSETSF2 => TCSETS,
        TCSETSW2 => TCSETSW,
        TCGETS2 => TCGETS,
        _ => 0,
    };
    if new != 0 {
        sc.set_arg(1, new as u64);
    }
    sc.need_exit = matches!(sc.args[1] as u32, TCGETS2 | FICLONE);
    Ok(())
}

fn duplicate(sc: &mut Syscall, fd: u64) {
    sc.new_nr = crate::arch::nr::FCNTL;
    sc.new_args = [fd, libc::F_DUPFD_CLOEXEC as u64, 0, 0, 0, 0];
}

/// Offset of `c_cflag` and of `c_ispeed`/`c_ospeed` in `struct termios2`.
const CFLAG: u64 = 8;
const ISPEED: u64 = 36;

const CBAUD: u32 = 0o10017;
const CBAUDEX: u32 = 0o10000;
const CIBAUD_SHIFT: u32 = 16;

fn baud(code: u32) -> u32 {
    const LOW: [u32; 16] = [
        0, 50, 75, 110, 134, 150, 200, 300, 600, 1200, 1800, 2400, 4800, 9600, 19200, 38400,
    ];
    const HIGH: [u32; 16] = [
        0, 57600, 115200, 230400, 460800, 500000, 576000, 921600, 1000000, 1152000, 1500000,
        2000000, 2500000, 3000000, 3500000, 4000000,
    ];
    let i = (code & 0o17) as usize;
    if code & CBAUDEX != 0 {
        HIGH[i]
    } else {
        LOW[i]
    }
}

pub fn exit(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) {
    let _ = ctx;
    if sc.nr != crate::arch::nr::IOCTL {
        return;
    }
    let ret = t.regs.ret();
    match sc.args[1] as u32 {
        FICLONE if ret == -(libc::EACCES as i64) => sc.result = Some(-(libc::EOPNOTSUPP as i64)),
        TCGETS2 if ret == 0 => {
            let addr = sc.args[2];
            let Ok(cflag) = mem::read_pod::<u32>(t.pid, addr + CFLAG) else {
                return;
            };
            let ospeed = baud(cflag & CBAUD);
            let ispeed = match (cflag >> CIBAUD_SHIFT) & CBAUD {
                0 => ospeed,
                code => baud(code),
            };
            let _ = mem::write_pod(t.pid, addr + ISPEED, &[ispeed, ospeed]);
        }
        // Its `struct dma_buf_export_sync_file` has the flags, then the file.
        DMA_BUF_IOCTL_EXPORT_SYNC_FILE if ret >= 0 && sc.new_nr != sc.nr => {
            sc.result = Some(match mem::write_pod(t.pid, sc.args[2] + 4, &(ret as i32)) {
                Ok(()) => 0,
                Err(error) => error.ret(),
            });
        }
        _ => {}
    }
}
