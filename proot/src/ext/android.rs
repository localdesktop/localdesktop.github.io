//! Android's app seccomp policy kills or traps some syscalls with SIGSYS (the `set*id` family,
//! `setgroups`, ...) before the tracer's own filter can trace them. When a tracee gets such a
//! SIGSYS, the tracer runs the syscall through the normal pipeline as if it had been traced,
//! writes the emulated result to x0 and suppresses the signal.
//!
//! The syscall never ran. The id syscalls, SysV IPC, `statx` (Android 8 and 9) and `openat2` go through the
//! pipeline: an answer is written to x0, and a syscall the pipeline replaced (SysV IPC runs
//! `ppoll`, `openat`, `mmap`... in the guest, `statx` runs `newfstatat`, `openat2` runs `openat`) is restarted from the
//! `svc` with the new number, its exit handled as usual. `accept`, which bionic never uses and
//! glibc calls with no fallback, is restarted the same way as `accept4` without flags. The
//! rest get what PRoot answers, `ENOSYS` by default, which makes libc fall back to an older
//! syscall the policy allows.

use crate::arch::nr;
use crate::ctx::Ctx;
use crate::errno::Errno;
use crate::ext::sysvipc;
use crate::log;
use crate::syscall::{self, translate, Syscall};
use crate::tracee::{Expect, Tracee};

pub const TRAPPED: &[i64] = &[];

/// Syscalls the enter pipeline can answer without the kernel.
const EMULATED: &[i64] = &[
    nr::SETUID,
    nr::SETGID,
    nr::SETREUID,
    nr::SETREGID,
    nr::SETRESUID,
    nr::SETRESGID,
    nr::SETFSUID,
    nr::SETFSGID,
    nr::SETGROUPS,
    nr::CHROOT,
    nr::CAPSET,
    nr::UNSHARE,
    nr::MOUNT,
    nr::UMOUNT2,
    nr::PIVOT_ROOT,
    nr::MOUNT_SETATTR,
];

/// `t` is stopped for signal delivery of a SIGSYS with `si_code == SYS_SECCOMP` for syscall
/// `nr`. Returns `true` when it was emulated (the supervisor then suppresses the signal).
pub fn on_sigsys(ctx: &mut Ctx, t: &mut Tracee, nr: i64) -> bool {
    if !ctx.kernel.host_seccomp {
        return false;
    }
    let mut sc = Syscall::of(t);
    sc.nr = nr;
    sc.new_nr = nr;
    if nr == nr::ACCEPT {
        sc.new_nr = nr::ACCEPT4;
        sc.new_args[3] = 0;
    }
    if EMULATED.contains(&nr)
        || sysvipc::TRAPPED.contains(&nr)
        || matches!(nr, nr::STATX | nr::ACCEPT | nr::OPENAT2)
    {
        syscall::emulate(ctx, t, &mut sc);
    }
    let older = match nr {
        _ if sc.result.is_some() => Ok(()),
        nr::STATX => translate::statx_as_stat(t, &mut sc),
        nr::OPENAT2 => translate::openat2_as_openat(t, &mut sc),
        _ => Ok(()),
    };
    if let Err(e) = older {
        sc.fail(e);
    }
    if sc.result.is_none() && sc.new_nr != nr {
        log!(
            2,
            "[{}] SIGSYS for syscall {} restarted as {}",
            t.pid,
            nr,
            sc.new_nr
        );
        t.regs.pc -= 4;
        t.regs.x[8] = sc.new_nr as u64;
        t.regs.x[..6].copy_from_slice(&sc.new_args);
        t.expect = Expect::Restarted;
        t.sys = Some(sc);
        return true;
    }
    let ret = sc.result.unwrap_or_else(|| fallback(nr, &sc.args));
    log!(2, "[{}] SIGSYS for syscall {} emulated: {}", t.pid, nr, ret);
    t.regs.set_ret(ret);
    true
}

fn fallback(nr: i64, args: &[u64; 6]) -> i64 {
    match nr {
        nr::SETGROUPS => 0,
        nr::SETRESUID | nr::SETRESGID => {
            let (mut r, mut e, mut s) = (0, 0, 0);
            // SAFETY: valid out pointers. The tracer runs as the same user as the guest.
            let ok = unsafe {
                if nr == nr::SETRESUID {
                    libc::getresuid(&mut r, &mut e, &mut s)
                } else {
                    libc::getresgid(&mut r, &mut e, &mut s)
                }
            } == 0;
            let unchanged = |want: u64, have: u32| want as u32 == u32::MAX || want as u32 == have;
            if ok && unchanged(args[0], r) && unchanged(args[1], e) && unchanged(args[2], s) {
                0
            } else {
                Errno::EPERM.ret()
            }
        }
        _ => Errno::ENOSYS.ret(),
    }
}
