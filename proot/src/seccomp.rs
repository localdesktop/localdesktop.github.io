//! The BPF filter the first guest process installs before its first `execve`. It returns
//! `SECCOMP_RET_TRACE` for the trapped syscalls (for `ioctl`, only the request numbers in
//! [`crate::ext::ioctl`] and those of a GPU or a camera) and `SECCOMP_RET_ALLOW` for everything else, so most syscalls never stop
//! at the tracer. Rejects non-aarch64 audit arches.
//!
//! The syscall number is matched with a binary search tree, so an untraced syscall costs a
//! handful of BPF instructions however many numbers are trapped.

use crate::arch::{nr, LOADER_ADDRESS};
use crate::errno::{Errno, Result};
use crate::ext::{self, camera, namespaces};
use crate::fast::shared::SHARED_MEMORY;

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
/// High half of `seccomp_data.instruction_pointer`.
const OFF_PC_HIGH: u32 = 12;
/// Low half of `seccomp_data.args[i]` (little-endian).
const fn off_arg(i: usize) -> u32 {
    16 + 8 * i as u32
}

/// BPF opcodes (`linux/bpf_common.h`), which the `libc` crate lacks on Android.
const LD_W_ABS: u16 = 0x20; // BPF_LD | BPF_W | BPF_ABS
const AND_K: u16 = 0x54; // BPF_ALU | BPF_AND | BPF_K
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

/// The word at `.0` has the value `.2` in the bits `.1`.
type Check = (u32, u32, u32);

/// What the filter does for one syscall number.
#[derive(Clone)]
enum Action {
    Trace,
    /// Trace only when one of them is so.
    TraceIf(Vec<Check>),
    /// Trace only when argument `.0` is not 0.
    TraceIfNonZero(usize),
    Errno(i32),
}

fn rules(gpu: bool, has_camera: bool) -> Vec<(u32, Action)> {
    let full = trapped();
    let mut rules: Vec<(u32, Action)> = full.iter().map(|&n| (n as u32, Action::Trace)).collect();
    let is = |arg, values: &[u32]| -> Vec<Check> {
        let check = |&value| (off_arg(arg), u32::MAX, value);
        values.iter().map(check).collect()
    };
    let mut ioctl = is(1, ext::ioctl::trapped_requests());
    // See `ext::controller`.
    ioctl.push((off_arg(1), 0xff00, u32::from(b'E') << 8));
    ioctl.extend(is(1, &[namespaces::SIOCGIFINDEX]));
    // See `crate::fast::inside`.
    let exec = libc::PROT_EXEC as u32;
    let runs = vec![(off_arg(2), exec, exec)];
    let mut mmap = runs.clone();
    if gpu {
        ioctl.push((off_arg(1), 0xff00, u32::from(b'd') << 8));
        let bit = (SHARED_MEMORY >> 32) as u32;
        mmap.push((off_arg(5) + 4, bit, bit));
    }
    if has_camera {
        ioctl.push((off_arg(1), 0xff00, u32::from(b'V') << 8));
        mmap.push((off_arg(5), camera::OFFSET_MASK, camera::OFFSET));
    }
    let prctl = is(0, ext::kompat::TRAPPED_PRCTL_OPTIONS);
    let clone = namespaces::FLAGS.map(|flag| (off_arg(0), flag, flag));
    for (n, checks) in [
        (nr::IOCTL, ioctl),
        (nr::MMAP, mmap),
        (nr::MPROTECT, runs),
        (nr::PRCTL, prctl),
        (nr::CLONE, clone.to_vec()),
        // See `ext::android`.
        (nr::RT_SIGACTION, is(0, &[libc::SIGSYS as u32])),
        (nr::KILL, is(0, &[1, u32::MAX])),
        (nr::TGKILL, is(0, &[1])),
    ] {
        if !checks.is_empty() && !full.contains(&n) {
            rules.push((n as u32, Action::TraceIf(checks)));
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

fn emit_action(out: &mut Vec<libc::sock_filter>, action: &Action) {
    match action {
        Action::Trace => out.push(stmt(RET_K, RET_TRACE)),
        Action::Errno(e) => out.push(stmt(RET_K, RET_ERRNO | (*e as u32 & 0xffff))),
        Action::TraceIf(checks) => {
            let mut left = checks.len() * 3;
            for &(at, mask, value) in checks {
                left -= 3;
                out.push(stmt(LD_W_ABS, at));
                out.push(stmt(AND_K, mask));
                out.push(jump(JEQ_K, value, left as u8 + 1, 0));
            }
            out.push(stmt(RET_K, RET_ALLOW));
            out.push(stmt(RET_K, RET_TRACE));
        }
        &Action::TraceIfNonZero(arg) => {
            out.push(stmt(LD_W_ABS, off_arg(arg)));
            out.push(jump(JEQ_K, 0, 0, 3));
            out.push(stmt(LD_W_ABS, off_arg(arg) + 4));
            out.push(jump(JEQ_K, 0, 0, 1));
            out.push(stmt(RET_K, RET_ALLOW));
            out.push(stmt(RET_K, RET_TRACE));
        }
    }
}

fn action_len(action: &Action) -> usize {
    match action {
        Action::Trace | Action::Errno(_) => 1,
        Action::TraceIf(checks) => checks.len() * 3 + 2,
        Action::TraceIfNonZero(_) => 6,
    }
}

/// Leaves of the tree hold up to this many numbers, matched one by one.
const LEAF: usize = 4;

/// Emits a decision tree for `rules` (sorted, accumulator holding the syscall number). Every path
/// ends in a return.
fn emit_tree(out: &mut Vec<libc::sock_filter>, rules: &[(u32, Action)]) {
    if rules.len() <= LEAF {
        for (n, action) in rules {
            out.push(jump(JEQ_K, *n, 0, action_len(action) as u8));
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

/// The filter program. With `gpu`, for [`crate::fast::msm`] as well, and with `has_camera` for
/// [`crate::ext::camera`].
pub fn program(gpu: bool, has_camera: bool) -> Vec<libc::sock_filter> {
    let mut out = vec![
        stmt(LD_W_ABS, OFF_ARCH),
        jump(JEQ_K, AUDIT_ARCH_AARCH64, 1, 0),
        stmt(RET_K, RET_KILL),
        // The loader, and what of it answers syscalls (see `crate::fast`), uses host paths.
        stmt(LD_W_ABS, OFF_PC_HIGH),
        jump(JEQ_K, (LOADER_ADDRESS >> 32) as u32, 0, 1),
        stmt(RET_K, RET_ALLOW),
        stmt(LD_W_ABS, OFF_NR),
    ];
    emit_tree(&mut out, &rules(gpu, has_camera));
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
