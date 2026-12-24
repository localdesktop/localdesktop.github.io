//! State shared by every tracee: configuration, the tracee table, and extension state that is
//! global to the guest (System V IPC objects).

use std::collections::HashMap;

use crate::config::Config;
use crate::ext;
use crate::fast::Fast;
use crate::tracee::Tracee;

pub struct Ctx {
    pub cfg: Config,
    /// Every live tracee except the one being handled: the supervisor takes the current tracee
    /// out while it runs a handler, so a handler gets `&mut Tracee` and `&mut Ctx` at once and can
    /// still look at the others here (e.g. `/proc/<pid>/exe` of another guest process).
    pub tracees: HashMap<i32, Tracee>,
    /// Kernel quirks probed once at start.
    pub kernel: KernelInfo,
    pub ext: ext::Global,
    pub fast: Option<Fast>,
    /// Exit status of the first guest process, once it has exited.
    pub first_exit: Option<i32>,
    pub first_pid: i32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct KernelInfo {
    /// Kernels before 4.8 report the seccomp stop before the syscall-enter stop, and don't
    /// re-run the filter when the tracer changes the syscall at a seccomp stop.
    pub seccomp_before_ptrace_enter: bool,
    /// `process_vm_readv`/`writev` work on tracees (false: fall back to `/proc/<pid>/mem`).
    pub process_vm: bool,
    /// The tracer's own seccomp filter is installed: only trapped syscalls stop. False when the
    /// kernel refused it; every syscall then stops at enter and exit.
    pub seccomp: bool,
    /// The tracer itself runs under a seccomp filter (Android's app policy), so a guest SIGSYS
    /// may come from that policy and is emulated by [`crate::ext::android`].
    pub host_seccomp: bool,
}

impl Ctx {
    /// The configuration paths of `t` resolve in: the guest's, or the one its `chroot` made.
    pub fn cfg_of<'a>(&'a self, t: &'a Tracee) -> &'a Config {
        t.root.as_deref().unwrap_or(&self.cfg)
    }

    pub fn new(cfg: Config) -> Ctx {
        Ctx {
            cfg,
            tracees: HashMap::new(),
            kernel: KernelInfo::default(),
            ext: ext::Global::default(),
            fast: None,
            first_exit: None,
            first_pid: 0,
        }
    }
}
