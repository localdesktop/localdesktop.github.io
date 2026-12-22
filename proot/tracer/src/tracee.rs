//! One traced guest thread.

use std::path::PathBuf;
use std::rc::Rc;

use crate::arch::Regs;
use crate::config::Config;
use crate::execve;
use crate::ext;
use crate::syscall::Syscall;

/// What the supervisor expects the next stop of this tracee to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Expect {
    /// Running freely; the next stop is a seccomp stop, an event or a signal.
    #[default]
    Free,
    /// Resumed with `PTRACE_SYSCALL` after handling the enter side: the next syscall stop is the
    /// exit of [`Tracee::sys`].
    SyscallExit,
    /// Pre-4.8 kernels: a seccomp stop was handled, the syscall-enter stop that follows must be
    /// ignored (resumed with `PTRACE_SYSCALL` again), then comes the exit.
    SyscallEnterThenExit,
    /// A syscall the host policy trapped was replaced from its SIGSYS stop and restarted: its
    /// enter and seccomp stops are not new syscalls, its exit is [`Tracee::sys`]'s.
    Restarted,
}

#[derive(Default)]
pub struct Tracee {
    pub pid: i32,
    /// Thread group id (the process).
    pub tgid: i32,
    /// pid of the tracee that created this one, 0 for the first.
    pub parent: i32,
    pub expect: Expect,
    /// Registers read at the current stop. Handlers edit them; the supervisor writes them back
    /// when they changed.
    pub regs: Regs,
    /// The syscall between its enter and exit stops.
    pub sys: Option<Syscall>,
    /// Guest path of the program this process runs, for `/proc/<pid>/exe`.
    pub exe: PathBuf,
    /// Set by execve enter; consumed by execve exit to start the loader.
    pub exec: Option<execve::Pending>,
    /// The next SIGSYS this tracee gets is one the tracer caused (a skipped syscall on a kernel
    /// whose seccomp policy traps syscall -1): swallow it.
    pub ignore_next_sigsys: bool,
    /// Just created, with SIGSYS still blocked: see `Supervisor::on_start_syscall`.
    pub starting: bool,
    /// The rootfs and binds after a `chroot` into a guest directory (inherited by children).
    pub root: Option<Rc<Config>>,
    /// Per-thread extension state (fake ids, attached SysV shm segments...).
    pub ext: ext::PerTracee,
    /// Exited or detached; the supervisor drops it.
    pub gone: bool,
}

impl Tracee {
    pub fn new(pid: i32) -> Tracee {
        Tracee {
            pid,
            tgid: pid,
            ..Default::default()
        }
    }

    /// State of a new tracee created by `parent` with `clone(flags)` / `fork` / `vfork`.
    /// Inherits exe and extension state; `CLONE_THREAD` makes it share `tgid`.
    pub fn child_of(parent: &Tracee, pid: i32, clone_flags: u64) -> Tracee {
        let thread = clone_flags & libc::CLONE_THREAD as u64 != 0;
        Tracee {
            pid,
            tgid: if thread { parent.tgid } else { pid },
            parent: parent.pid,
            exe: parent.exe.clone(),
            root: parent.root.clone(),
            ext: parent.ext.child(clone_flags),
            ..Default::default()
        }
    }
}
