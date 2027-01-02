//! Thin wrappers over the OS calls the tracer makes on its own behalf: ptrace, waitpid,
//! register sets, seccomp. All return `crate::Result`.

use std::ffi::{c_void, CString};
use std::fs::OpenOptions;
use std::mem::{size_of, MaybeUninit};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::arch::{nr, Regs};
use crate::errno::{Errno, Result};

const NT_PRSTATUS: usize = 1;
const NT_ARM_SYSTEM_CALL: usize = 0x404;

/// ptrace requests, options and events (`linux/ptrace.h`), spelled out because the `libc`
/// crate types them differently on Linux and Android.
pub mod pt {
    pub const PEEKDATA: u32 = 2;
    pub const POKEDATA: u32 = 5;
    pub const CONT: u32 = 7;
    pub const SYSCALL: u32 = 24;
    pub const GETEVENTMSG: u32 = 0x4201;
    pub const GETSIGINFO: u32 = 0x4202;
    pub const SETSIGINFO: u32 = 0x4203;
    pub const GETREGSET: u32 = 0x4204;
    pub const SETREGSET: u32 = 0x4205;
    pub const SEIZE: u32 = 0x4206;
    pub const LISTEN: u32 = 0x4208;
    pub const PEEKSIGINFO: u32 = 0x4209;
    pub const GETSIGMASK: u32 = 0x420a;

    pub const O_TRACESYSGOOD: u32 = 0x1;
    pub const O_TRACEFORK: u32 = 0x2;
    pub const O_TRACEVFORK: u32 = 0x4;
    pub const O_TRACECLONE: u32 = 0x8;
    pub const O_TRACEEXEC: u32 = 0x10;
    pub const O_TRACESECCOMP: u32 = 0x80;
    pub const O_EXITKILL: u32 = 0x10_0000;

    pub const EVENT_FORK: i32 = 1;
    pub const EVENT_VFORK: i32 = 2;
    pub const EVENT_CLONE: i32 = 3;
    pub const EVENT_EXEC: i32 = 4;
    pub const EVENT_SECCOMP: i32 = 7;
    pub const EVENT_STOP: i32 = 128;
}

/// `si_code` of a SIGSYS raised by a `SECCOMP_RET_TRAP` filter.
pub const SYS_SECCOMP: i32 = 1;

fn check(ret: libc::c_long) -> Result<libc::c_long> {
    if ret < 0 {
        Err(Errno::last())
    } else {
        Ok(ret)
    }
}

/// `ptrace(request, pid, addr, data)`.
pub fn ptrace(request: u32, pid: i32, addr: usize, data: usize) -> Result<libc::c_long> {
    // SAFETY: the caller passes addresses valid for `request`.
    check(unsafe { libc::ptrace(request as _, pid, addr as *mut c_void, data as *mut c_void) })
}

fn regset<T>(request: u32, pid: i32, kind: usize, value: *mut T) -> Result<()> {
    let mut iov = libc::iovec {
        iov_base: value as *mut c_void,
        iov_len: size_of::<T>(),
    };
    ptrace(request, pid, kind, &mut iov as *mut _ as usize).map(drop)
}

/// `PTRACE_GETREGSET NT_PRSTATUS`.
pub fn get_regs(pid: i32) -> Result<Regs> {
    let mut regs = Regs::default();
    regset(pt::GETREGSET, pid, NT_PRSTATUS, &mut regs)?;
    Ok(regs)
}

/// `PTRACE_SETREGSET NT_PRSTATUS`.
pub fn set_regs(pid: i32, regs: &Regs) -> Result<()> {
    let mut regs = *regs;
    regset(pt::SETREGSET, pid, NT_PRSTATUS, &mut regs)
}

/// Changes the syscall the tracee is about to run (`PTRACE_SETREGSET NT_ARM_SYSTEM_CALL`).
/// Writing x8 alone does not do it on arm64. `-1` skips the syscall.
pub fn set_syscall_nr(pid: i32, nr: i64) -> Result<()> {
    let mut nr = nr as i32;
    regset(pt::SETREGSET, pid, NT_ARM_SYSTEM_CALL, &mut nr)
}

/// `PTRACE_GETSIGINFO`.
pub fn get_siginfo(pid: i32) -> Result<libc::siginfo_t> {
    let mut info = MaybeUninit::<libc::siginfo_t>::zeroed();
    ptrace(pt::GETSIGINFO, pid, 0, info.as_mut_ptr() as usize)?;
    // SAFETY: zero-initialised and filled by the kernel.
    Ok(unsafe { info.assume_init() })
}

/// `PTRACE_SETSIGINFO`.
pub fn set_siginfo(pid: i32, info: &libc::siginfo_t) -> Result<()> {
    ptrace(pt::SETSIGINFO, pid, 0, info as *const _ as usize).map(drop)
}

/// Whether a stopped tracee blocks `sig` (`PTRACE_GETSIGMASK`).
pub fn blocks_signal(pid: i32, sig: i32) -> bool {
    let mut mask = 0u64;
    ptrace(
        pt::GETSIGMASK,
        pid,
        size_of::<u64>(),
        &mut mask as *mut _ as usize,
    )
    .is_ok()
        && mask & (1 << (sig - 1)) != 0
}

/// Whether the process of `pid` has a handler for `sig`. True if nobody can tell.
pub fn catches_signal(pid: i32, sig: i32) -> bool {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let caught = status.lines().find_map(|it| it.strip_prefix("SigCgt:"));
    let caught = caught.and_then(|it| u64::from_str_radix(it.trim(), 16).ok());
    caught.is_none_or(|it| it & (1 << (sig - 1)) != 0)
}

/// The syscall number of a `SYS_SECCOMP` SIGSYS (`si_syscall`, not exposed by the `libc` crate).
pub fn siginfo_syscall(info: &libc::siginfo_t) -> i64 {
    // `struct { void *_call_addr; int _syscall; unsigned _arch; }` follows the three-int header
    // padded to 16 bytes on 64-bit.
    // SAFETY: siginfo_t is 128 bytes; offset 24 is within it.
    unsafe { ptr::read_unaligned((info as *const _ as *const u8).add(24) as *const i32) as i64 }
}

/// `PTRACE_GETEVENTMSG` (new pid for fork events, exit status for exit events).
pub fn get_event_msg(pid: i32) -> Result<u64> {
    let mut msg: libc::c_ulong = 0;
    ptrace(pt::GETEVENTMSG, pid, 0, &mut msg as *mut _ as usize)?;
    Ok(msg as u64)
}

/// The syscall for which a guest's own filter has sent a SIGSYS that `pid` hasn't got yet.
pub fn pending_trap(pid: i32) -> Option<i64> {
    const MOST: usize = 4;
    // `struct ptrace_peeksiginfo_args`: from the first one on, no flags, and how many.
    let which = [0u64, (MOST as u64) << 32];
    let mut signals: [MaybeUninit<libc::siginfo_t>; MOST] = [const { MaybeUninit::zeroed() }; MOST];
    let count = ptrace(
        pt::PEEKSIGINFO,
        pid,
        which.as_ptr() as usize,
        signals.as_mut_ptr() as usize,
    )
    .ok()?;
    let mut signals = signals.iter().take(count as usize);
    signals.find_map(|it| {
        // SAFETY: zero-initialised, and the first `count` are filled by the kernel.
        let it = unsafe { it.assume_init_ref() };
        let is_trap = it.si_signo == libc::SIGSYS && it.si_code == SYS_SECCOMP && it.si_errno != 0;
        is_trap.then(|| siginfo_syscall(it))
    })
}

/// Resumes a stopped tracee with `request` (`PTRACE_CONT`, `PTRACE_SYSCALL`, `PTRACE_LISTEN`),
/// delivering `sig` (0 for none).
pub fn resume(request: u32, pid: i32, sig: i32) -> Result<()> {
    ptrace(request, pid, 0, sig as usize).map(drop)
}

pub fn seize(pid: i32, options: u32) -> Result<()> {
    ptrace(pt::SEIZE, pid, 0, options as usize).map(drop)
}

/// `waitpid(-1, __WALL)`, retried on `EINTR`. Returns the pid and its raw status.
pub fn wait_any() -> Result<(i32, i32)> {
    loop {
        let mut status = 0;
        // SAFETY: plain syscall with a valid status pointer.
        let pid = unsafe { libc::waitpid(-1, &mut status, libc::__WALL) };
        if pid >= 0 {
            return Ok((pid, status));
        }
        let e = Errno::last();
        if e.0 != libc::EINTR {
            return Err(e);
        }
    }
}

/// Swaps two files in one step. `false` when one is missing or the kernel can't.
pub fn exchange(a: &Path, b: &Path) -> bool {
    let c_path = |path: &Path| CString::new(path.as_os_str().as_bytes());
    let (Ok(a), Ok(b)) = (c_path(a), c_path(b)) else {
        return false;
    };
    // SAFETY: valid C strings.
    unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_EXCHANGE,
        ) == 0
    }
}

/// Major and minor version of the running kernel.
pub fn kernel_version() -> (u32, u32) {
    let mut uts = MaybeUninit::<libc::utsname>::zeroed();
    // SAFETY: valid out pointer.
    if unsafe { libc::uname(uts.as_mut_ptr()) } != 0 {
        return (0, 0);
    }
    // SAFETY: uname filled it.
    let uts = unsafe { uts.assume_init() };
    let release: Vec<u8> = uts
        .release
        .iter()
        .take_while(|&&c| c != 0)
        .copied()
        .collect();
    let mut parts = release.split(|&c| c == b'.').map(|p| {
        p.iter()
            .take_while(|c| c.is_ascii_digit())
            .fold(0u32, |n, &c| n * 10 + (c - b'0') as u32)
    });
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

/// A new file in `dir`, already unlinked: it lives as long as the tracer keeps it open.
pub fn unlinked_file(dir: &Path) -> Result<OwnedFd> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    for _ in 0..64 {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!(".ldproot-{}-{n}", std::process::id()));
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(f) => {
                let _ = std::fs::remove_file(&path);
                return Ok(f.into());
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => break,
        }
    }
    Err(Errno(libc::ENOSPC))
}

/// Whether the kernel, and Android's policy, let programs use `statx`.
pub fn has_statx() -> bool {
    let mut about = [0u64; 32];
    // SAFETY: `about` has the size of a `struct statx`.
    unsafe {
        libc::syscall(
            nr::STATX,
            0,
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            0,
            about.as_mut_ptr(),
        ) == 0
    }
}
