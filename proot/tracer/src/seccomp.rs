//! The BPF filter the first guest process installs before its first `execve`. It returns
//! `SECCOMP_RET_TRACE` for the trapped syscalls (for `ioctl`, only the request numbers in
//! [`crate::ext::ioctl`]) and `SECCOMP_RET_ALLOW` for everything else, so most syscalls never stop
//! at the tracer. Rejects non-aarch64 audit arches.
//!
//! The syscall number is matched with a binary search tree, so an untraced syscall costs a
//! handful of BPF instructions however many numbers are trapped.

use crate::arch::nr;
use crate::errno::{Errno, Result};
use crate::ext;

/// Every syscall number the tracer needs to see: [`crate::syscall::translate::TRAPPED`],
/// [`crate::execve::TRAPPED`] and [`crate::ext::trapped`], sorted and deduplicated.
pub fn trapped() -> Vec<i64> {
    let mut v = [crate::syscall::translate::TRAPPED, crate::execve::TRAPPED].concat();
    v.extend(crate::ext::trapped());
    v.sort_unstable();
    v.dedup();
    v
}

const AUDIT_ARCH_AARCH64: u32 = 0xc000_00b7;
const RET_KILL: u32 = 0;
const RET_ERRNO: u32 = 0x0005_0000;
const RET_TRACE: u32 = 0x7ff0_0000;
const RET_ALLOW: u32 = 0x7fff_0000;

const OFF_NR: u32 = 0;
const OFF_ARCH: u32 = 4;
/// Low half of `seccomp_data.args[i]` (little-endian).
const fn off_arg(i: usize) -> u32 {
    16 + 8 * i as u32
}

/// BPF opcodes (`linux/bpf_common.h`), which the `libc` crate lacks on Android.
const LD_W_ABS: u16 = 0x20; // BPF_LD | BPF_W | BPF_ABS
const JEQ_K: u16 = 0x15; // BPF_JMP | BPF_JEQ | BPF_K
const JGE_K: u16 = 0x35; // BPF_JMP | BPF_JGE | BPF_K
const JA: u16 = 0x05; // BPF_JMP | BPF_JA
const RET_K: u16 = 0x06; // BPF_RET | BPF_K

fn stmt(code: u16, k: u32) -> libc::sock_filter {
    libc::sock_filter {
        code,
        jt: 0,
        jf: 0,
        k,
    }
}

fn jump(code: u16, k: u32, jt: u8, jf: u8) -> libc::sock_filter {
    libc::sock_filter { code, jt, jf, k }
}

/// What the filter does for one syscall number.
#[derive(Clone, Copy)]
enum Action {
    Trace,
    /// Trace only when argument `.0` (low 32 bits) is one of `.1`.
    TraceIf(usize, &'static [u32]),
    /// Trace only when argument `.0` is not 0.
    TraceIfNonZero(usize),
    Errno(i32),
}

fn rules() -> Vec<(u32, Action)> {
    let full = trapped();
    let mut rules: Vec<(u32, Action)> = full.iter().map(|&n| (n as u32, Action::Trace)).collect();
    let partial = [
        (
            nr::IOCTL,
            Action::TraceIf(1, ext::ioctl::trapped_requests()),
        ),
        (
            nr::PRCTL,
            Action::TraceIf(0, ext::kompat::TRAPPED_PRCTL_OPTIONS),
        ),
    ];
    for (n, action) in partial {
        if let Action::TraceIf(_, values) = action {
            if !values.is_empty() && !full.contains(&n) {
                rules.push((n as u32, action));
            }
        }
    }
    for &(n, arg) in crate::syscall::translate::TRAPPED_WITH_ADDRESS {
        if !full.contains(&n) {
            rules.push((n as u32, Action::TraceIfNonZero(arg)));
        }
    }
    for &(n, e) in ext::kompat::ERRNO {
        if !full.contains(&n) {
            rules.push((n as u32, Action::Errno(e.0)));
        }
    }
    rules.retain(|&(n, _)| n as i64 <= nr::MAX);
    rules.sort_unstable_by_key(|r| r.0);
    rules
}

fn emit_action(out: &mut Vec<libc::sock_filter>, action: Action) {
    match action {
        Action::Trace => out.push(stmt(RET_K, RET_TRACE)),
        Action::Errno(e) => out.push(stmt(RET_K, RET_ERRNO | (e as u32 & 0xffff))),
        Action::TraceIf(arg, values) => {
            out.push(stmt(LD_W_ABS, off_arg(arg)));
            let n = values.len();
            for (i, &v) in values.iter().enumerate() {
                out.push(jump(JEQ_K, v, (n - i) as u8, 0));
            }
            out.push(stmt(RET_K, RET_ALLOW));
            out.push(stmt(RET_K, RET_TRACE));
        }
        Action::TraceIfNonZero(arg) => {
            out.push(stmt(LD_W_ABS, off_arg(arg)));
            out.push(jump(JEQ_K, 0, 0, 3));
            out.push(stmt(LD_W_ABS, off_arg(arg) + 4));
            out.push(jump(JEQ_K, 0, 0, 1));
            out.push(stmt(RET_K, RET_ALLOW));
            out.push(stmt(RET_K, RET_TRACE));
        }
    }
}

fn action_len(action: Action) -> usize {
    match action {
        Action::Trace | Action::Errno(_) => 1,
        Action::TraceIf(_, values) => values.len() + 3,
        Action::TraceIfNonZero(_) => 6,
    }
}

/// Leaves of the tree hold up to this many numbers, matched one by one.
const LEAF: usize = 4;

/// Emits a decision tree for `rules` (sorted, accumulator holding the syscall number). Every path
/// ends in a return.
fn emit_tree(out: &mut Vec<libc::sock_filter>, rules: &[(u32, Action)]) {
    if rules.len() <= LEAF {
        for &(n, action) in rules {
            out.push(jump(JEQ_K, n, 0, action_len(action) as u8));
            emit_action(out, action);
        }
        out.push(stmt(RET_K, RET_ALLOW));
        return;
    }
    let mid = rules.len() / 2;
    // `nr >= rules[mid]`: fall into the `JA` that skips the lower half.
    out.push(jump(JGE_K, rules[mid].0, 0, 1));
    let ja = out.len();
    out.push(stmt(JA, 0));
    emit_tree(out, &rules[..mid]);
    out[ja].k = (out.len() - ja - 1) as u32;
    emit_tree(out, &rules[mid..]);
}

/// The filter program.
pub fn program() -> Vec<libc::sock_filter> {
    let mut out = vec![
        stmt(LD_W_ABS, OFF_ARCH),
        jump(JEQ_K, AUDIT_ARCH_AARCH64, 1, 0),
        stmt(RET_K, RET_KILL),
        stmt(LD_W_ABS, OFF_NR),
    ];
    emit_tree(&mut out, &rules());
    out
}

/// `prctl(PR_SET_NO_NEW_PRIVS)` + `seccomp(SECCOMP_SET_MODE_FILTER)`. Called in the forked
/// child before `execve`: must not allocate.
pub fn install(program: &[libc::sock_filter]) -> Result<()> {
    let prog = libc::sock_fprog {
        len: program.len() as u16,
        filter: program.as_ptr() as *mut _,
    };
    // SAFETY: `prog` points to a valid program for the duration of the calls. The prctl form
    // works on every kernel with seccomp filters, unlike the seccomp(2) syscall (3.17+).
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            return Err(Errno::last());
        }
        if libc::prctl(
            libc::PR_SET_SECCOMP,
            libc::SECCOMP_MODE_FILTER,
            &prog as *const _,
        ) != 0
        {
            return Err(Errno::last());
        }
    }
    Ok(())
}
