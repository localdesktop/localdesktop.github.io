//! One traced guest thread.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use crate::arch::{Regs, SCRATCH_ADDRESS, SCRATCH_SLOT, SCRATCH_SLOTS};
use crate::config::Config;
use crate::execve;
use crate::ext;
use crate::fast::Sites;
use crate::syscall::Syscall;

/// What comes before [`Tracee::redo`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum First {
    /// An `rt_sigaction`, see `Supervisor::put_handler_back`.
    Handler,
    /// An `mmap` near the `svc` at this address, see [`crate::fast::map_page`].
    Page(u64),
}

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

thread_local! {
    /// Slots given back, and how many there were ever.
    static SLOTS: RefCell<(BTreeSet<u64>, u64)> = RefCell::default();
}

/// Which part of the scratch memory is this thread's, in whatever process it is. The lowest free
/// one, so that few pages are used.
pub struct Slot(u64);

impl Default for Slot {
    fn default() -> Slot {
        SLOTS.with_borrow_mut(|(free, count)| {
            Slot(free.pop_first().unwrap_or_else(|| {
                *count += 1;
                *count - 1
            }))
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        SLOTS.with_borrow_mut(|(free, _)| free.insert(self.0));
    }
}

impl Slot {
    /// Empty beyond the last one: what is there is the guest's.
    pub fn range(&self) -> Range<u64> {
        let at = |slot: u64| SCRATCH_ADDRESS + slot.min(SCRATCH_SLOTS) * SCRATCH_SLOT;
        at(self.0)..at(self.0 + 1)
    }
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
    pub slot: Slot,
    /// The syscall between its enter and exit stops.
    pub sys: Option<Syscall>,
    /// Guest path of the program this process runs, for `/proc/<pid>/exe`.
    pub exe: PathBuf,
    /// Set by execve enter; consumed by execve exit to start the loader.
    pub exec: Option<execve::Pending>,
    /// The next SIGSYS this tracee gets is one the tracer caused (a skipped syscall on a kernel
    /// whose seccomp policy traps syscall -1): swallow it.
    pub ignore_next_sigsys: bool,
    /// It runs something of ours first, and then this syscall once more.
    pub redo: Option<(Regs, First)>,
    /// Just created, with SIGSYS still blocked: see `Supervisor::on_start_syscall`.
    pub starting: bool,
    /// Shared by all that share memory.
    pub sites: Rc<RefCell<Sites>>,
    /// Signals to deliver once [`crate::fast`] is done.
    pub held: Vec<libc::siginfo_t>,
    /// The rootfs and binds after a `chroot` or a mount (inherited by children).
    pub root: Option<Rc<Config>>,
    /// The same for all that share their root and working directory (`CLONE_FS`).
    pub fs: Rc<()>,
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
            sites: if clone_flags & libc::CLONE_VM as u64 != 0 {
                parent.sites.clone()
            } else {
                Rc::new(RefCell::new(parent.sites.borrow().clone()))
            },
            root: parent.root.clone(),
            fs: if clone_flags & libc::CLONE_FS as u64 != 0 {
                parent.fs.clone()
            } else {
                Rc::default()
            },
            ext: parent.ext.child(pid, clone_flags),
            ..Default::default()
        }
    }
}
