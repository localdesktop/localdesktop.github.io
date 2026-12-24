//! Kernel compatibility: syscalls the guest libc tries that the device kernel or the tracer cannot handle get the answer that makes libc fall back (e.g. `clone3` returns `ENOSYS` so glibc uses `clone`, which ptrace follows).
//!
//! The answers in [`ERRNO`] come straight from the seccomp filter, without a stop; [`enter`]
//! gives the same answers when the tracer runs without seccomp. Also keeps the guest from making
//! itself undumpable, which would lock the tracer out of its memory.

use crate::arch::nr;
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::fast;
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

pub const TRAPPED: &[i64] = if cfg!(target_os = "android") {
    &[nr::MEMFD_CREATE, nr::SECCOMP]
} else {
    &[nr::SECCOMP]
};

/// Syscalls that fail with a fixed errno, answered by the seccomp filter itself.
pub const ERRNO: &[(i64, Errno)] = &[(nr::CLONE3, Errno::ENOSYS)];

/// `prctl` options the seccomp filter traps (the rest of `prctl` runs untraced).
pub const TRAPPED_PRCTL_OPTIONS: &[u32] =
    &[libc::PR_SET_DUMPABLE as u32, libc::PR_SET_SECCOMP as u32];

/// `memfd_create` names whose callers fall back to something Android allows: Qt's JIT
/// (executable memfd mappings), PHP's opcache lock (`F_SETLKW` on a memfd) and apk-tools'
/// `execveat` of a memfd. Entries are `(name, is_prefix)`.
const MEMFD_REFUSED: &[(&[u8], bool)] = &[
    (b"JITCode:", true),
    (b"opcache_lock", false),
    (b"lib/apk/exec/", true),
];

pub fn enter(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let _ = ctx;
    if let Some(&(_, e)) = ERRNO.iter().find(|&&(n, _)| n == sc.nr) {
        return Err(e);
    }
    match sc.nr {
        nr::PRCTL if sc.args[0] == libc::PR_SET_DUMPABLE as u64 => sc.skip(0),
        // Strict mode, or a filter. With a flag, or without the filter's address, it is a question.
        nr::SECCOMP if sc.args[..3] == [0, 0, 0] || sc.args[0] == 1 && sc.args[2] != 0 => {
            fast::turn_off(t)
        }
        nr::PRCTL if sc.args[0] == libc::PR_SET_SECCOMP as u64 && sc.args[1..3] != [2, 0] => {
            fast::turn_off(t)
        }
        nr::MEMFD_CREATE if TRAPPED.contains(&nr::MEMFD_CREATE) => {
            if let Ok(name) = mem::read_cstr(t.pid, sc.args[0], 249) {
                if MEMFD_REFUSED.iter().any(|&(p, prefix)| {
                    if prefix {
                        name.starts_with(p)
                    } else {
                        name == p
                    }
                }) {
                    return Err(Errno::EACCES);
                }
            }
        }
        _ => {}
    }
    Ok(())
}
