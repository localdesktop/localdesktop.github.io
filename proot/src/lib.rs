//! PRoot in Rust: runs an arm64 Linux rootfs without root, also inside an Android app.
//!
//! One tracer process supervises every guest process with ptrace and a seccomp filter, so only
//! the syscalls listed in [`seccomp::trapped`] stop at the tracer; everything else runs at native
//! speed. Only arm64 is supported.
//!
//! Based on PRoot, Copyright (C) 2015 STMicroelectronics, and its Termux fork
//! (<https://github.com/termux/proot>), both under the GNU GPL, version 2 or later.
//!
//! Not supported: `ptrace` inside the guest (`strace`, `gdb`): every guest process is already
//! traced, so the kernel answers `EPERM`.
//!
//! Life of a trapped syscall (see [`syscall`]):
//! 1. enter: [`ext`] pre-hooks, then [`syscall::translate`] turns guest paths into host paths, then
//!    [`ext`] post-hooks that work on host paths (fake root metadata, hard links).
//! 2. exit, only when something asked for it: the forced result is written, modified argument
//!    registers are restored, and results are fixed up (detranslated paths, fake ids, filtered
//!    directory listings).

#[cfg(not(all(
    target_arch = "aarch64",
    any(target_os = "linux", target_os = "android")
)))]
compile_error!("proot-rs only supports arm64 Linux and Android");

pub mod arch;
pub mod config;
pub mod ctx;
pub mod errno;
pub mod execve;
pub mod ext;
pub mod fast;
pub mod gpu;
pub mod log;
pub mod mem;
pub mod path;
pub mod seccomp;
pub mod supervisor;
pub mod sys;
pub mod syscall;
pub mod tracee;

pub use config::Config;
pub use ctx::Ctx;
pub use errno::{Errno, Result};
pub use supervisor::run;
pub use tracee::Tracee;
