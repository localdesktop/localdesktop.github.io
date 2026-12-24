//! The enter/exit pipeline every trapped syscall goes through.
//!
//! Handlers never touch registers directly. They read [`Syscall::args`] (as the guest passed
//! them) and edit [`Syscall::new_args`] / [`Syscall::new_nr`], or set [`Syscall::result`] to skip
//! the syscall and return a value. Data the tracer hands the kernel (translated paths, rewritten
//! `sockaddr`s, argv arrays) goes in the thread's slot of the scratch memory with
//! [`Syscall::push`].
//!
//! Order on enter: [`crate::ext::enter_pre`] (number-based emulation: SysV IPC, kompat, fake
//! ids), [`translate::enter`] (guest to host paths, sockets, execve), then
//! [`crate::ext::enter_post`] (work on host paths: fake-root metadata, hard links). A handler
//! that sets `result` or returns an error stops the pipeline: the syscall is skipped.
//!
//! On exit (only when [`Syscall::need_exit`] was set or arguments were changed): the forced
//! result is written, argument registers are restored (the arm64 syscall ABI preserves x1-x5,
//! and the guest relies on it), then [`translate::exit`] and [`crate::ext::exit`] fix results.

pub mod translate;

use std::path::PathBuf;

use crate::arch::STACK_SCRATCH_GAP;
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::mem;
use crate::tracee::Tracee;
use crate::{ext, log};

/// A translated path argument, kept for the post-hooks and the exit side.
#[derive(Clone, Debug, Default)]
pub struct PathArg {
    /// Argument index (0..6) that held the guest pointer.
    pub index: usize,
    /// The `dirfd` it was relative to (`AT_FDCWD` for absolute or cwd-relative).
    pub dirfd: i32,
    /// As the guest wrote it.
    pub guest_raw: PathBuf,
    /// Absolute canonical guest path (final symlink resolved only if the syscall follows it).
    pub guest: PathBuf,
    /// Host path passed to the kernel.
    pub host: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Syscall {
    /// Number the guest asked for.
    pub nr: i64,
    /// Arguments the guest passed (x0..x5 at enter).
    pub args: [u64; 6],
    /// Number the kernel will run. `-1` skips it (see `result`).
    pub new_nr: i64,
    pub new_args: [u64; 6],
    /// Value returned to the guest. Setting it at enter skips the syscall. A handler may also set
    /// it at exit to override the kernel's result.
    pub result: Option<i64>,
    /// Ask for the exit stop even though nothing was changed.
    pub need_exit: bool,
    /// Translated path arguments (at most two: rename, link...).
    pub paths: Vec<PathArg>,
    /// Lowest guest address used by `push` so far, and how low it may go.
    scratch: u64,
    floor: u64,
    /// The guest's stack pointer at enter.
    pub sp: u64,
    /// Per-syscall extension scratch data carried from enter to exit.
    pub ext: ext::PerSyscall,
    /// What [`translate::exit`] has to fix, decided at enter.
    pub translate: translate::Exit,
}

impl Syscall {
    pub fn of(t: &Tracee) -> Syscall {
        let regs = &t.regs;
        let slot = t.slot.range();
        let mut args = [0u64; 6];
        args.copy_from_slice(&regs.x[..6]);
        Syscall {
            nr: regs.nr(),
            args,
            new_nr: regs.nr(),
            new_args: args,
            result: None,
            need_exit: false,
            paths: Vec::new(),
            scratch: slot.end,
            floor: slot.start,
            sp: regs.sp,
            ext: ext::PerSyscall::default(),
            translate: translate::Exit::None,
        }
    }

    pub fn arg(&self, i: usize) -> u64 {
        self.new_args[i]
    }

    pub fn set_arg(&mut self, i: usize, v: u64) {
        self.new_args[i] = v;
    }

    /// Skip the syscall: the guest sees `ret`.
    pub fn skip(&mut self, ret: i64) {
        self.new_nr = -1;
        self.result = Some(ret);
    }

    pub fn fail(&mut self, e: Errno) {
        self.skip(e.ret());
    }

    pub fn skipped(&self) -> bool {
        self.new_nr == -1
    }

    pub fn changed(&self) -> bool {
        self.new_nr != self.nr || self.new_args != self.args
    }

    /// Copies `data` into the scratch memory and returns its guest address (16-byte aligned).
    pub fn push(&mut self, pid: i32, data: &[u8]) -> Result<u64> {
        loop {
            let addr = self.scratch.saturating_sub(data.len() as u64) & !15;
            if addr >= self.floor && mem::write(pid, addr, data).is_ok() {
                self.scratch = addr;
                return Ok(addr);
            }
            if self.floor == 0 {
                return Err(Errno::EFAULT);
            }
            // The loader hasn't mapped it yet, or the slot is too small or beyond the last one.
            self.scratch = self.sp.saturating_sub(STACK_SCRATCH_GAP);
            self.floor = 0;
        }
    }

    /// Pushes `s` with a trailing NUL.
    pub fn push_cstr(&mut self, pid: i32, s: &[u8]) -> Result<u64> {
        let mut v = Vec::with_capacity(s.len() + 1);
        v.extend_from_slice(s);
        v.push(0);
        self.push(pid, &v)
    }

    pub fn path(&self, index: usize) -> Option<&PathArg> {
        self.paths.iter().find(|p| p.index == index)
    }
}

/// Handles a syscall-enter or seccomp stop. Edits `t.regs` (the supervisor writes them back and
/// sets the syscall number) and leaves `t.sys` set when the exit stop is needed.
pub fn enter(ctx: &mut Ctx, t: &mut Tracee) {
    let mut sc = Syscall::of(t);
    let r = run_enter(ctx, t, &mut sc);
    if let Err(e) = r {
        sc.fail(e);
    }
    if sc.skipped() {
        ext::sysvipc::cancel(&mut sc);
    }
    log!(
        3,
        "[{}] enter {} {:x?} -> {} {:x?} result {:?}",
        t.pid,
        sc.nr,
        sc.args,
        sc.new_nr,
        sc.new_args,
        sc.result
    );
    t.regs.x[8] = sc.new_nr as u64;
    t.regs.x[..6].copy_from_slice(&sc.new_args);
    if sc.skipped() || sc.changed() || sc.need_exit || sc.result.is_some() {
        t.sys = Some(sc);
    } else {
        t.sys = None;
    }
}

/// Runs the enter hooks on `sc` without touching registers, for a syscall the tracer emulates
/// outside a syscall stop (see [`crate::ext::android`]). Errors land in `sc.result`.
pub fn emulate(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) {
    if let Err(e) = run_enter(ctx, t, sc) {
        sc.fail(e);
    }
    if sc.skipped() {
        ext::sysvipc::cancel(sc);
    }
}

fn run_enter(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    ext::enter_pre(ctx, t, sc)?;
    if sc.result.is_some() {
        return Ok(());
    }
    translate::enter(ctx, t, sc)?;
    if sc.result.is_some() {
        return Ok(());
    }
    ext::enter_post(ctx, t, sc)?;
    Ok(())
}

/// Handles the syscall-exit stop of `t.sys`. Edits `t.regs`.
pub fn exit(ctx: &mut Ctx, t: &mut Tracee) {
    let Some(mut sc) = t.sys.take() else { return };
    if let Some(r) = sc.result {
        t.regs.set_ret(r);
    }
    // Restore x1..x5 (x0 is the result). The arm64 syscall ABI preserves them.
    t.regs.x[1..6].copy_from_slice(&sc.args[1..6]);
    if !sc.skipped() {
        translate::exit(ctx, t, &mut sc);
        ext::exit(ctx, t, &mut sc);
    }
    if let Some(r) = sc.result {
        t.regs.set_ret(r);
    }
    log!(3, "[{}] exit {} -> {}", t.pid, sc.nr, t.regs.ret());
}
