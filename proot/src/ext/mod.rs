//! Behaviour beyond path translation. Each module owns its state types, its `TRAPPED` syscall
//! list, and the hooks below; this file only wires them in a fixed order.

pub mod android;
pub mod camera;
pub mod controller;
pub mod fake_id0;
pub mod hidden_files;
pub mod ioctl;
pub mod kompat;
pub mod link2symlink;
pub mod load;
pub mod namespaces;
pub mod netlink;
pub mod procfs;
pub mod sysvipc;

use crate::ctx::Ctx;
use crate::errno::Result;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

/// State shared by the whole guest.
#[derive(Default)]
pub struct Global {
    pub camera: camera::Global,
    pub load: load::Global,
    pub sysvipc: sysvipc::Global,
    pub fake_id0: fake_id0::Global,
    pub link2symlink: link2symlink::Global,
}

/// State of one tracee.
#[derive(Default, Clone)]
pub struct PerTracee {
    pub android: android::PerTracee,
    pub fake_id0: fake_id0::PerTracee,
    pub namespaces: namespaces::PerTracee,
    pub sysvipc: sysvipc::PerTracee,
}

impl PerTracee {
    /// State of a child created with `clone(flags)`.
    pub fn child(&self, pid: i32, clone_flags: u64) -> PerTracee {
        PerTracee {
            android: self.android.child(clone_flags),
            fake_id0: self.fake_id0.child(clone_flags),
            namespaces: self.namespaces.child(pid, clone_flags),
            sysvipc: self.sysvipc.child(clone_flags),
        }
    }
}

/// Data one hook carries from a syscall's enter to its exit.
#[derive(Default, Clone, Debug)]
pub struct PerSyscall {
    pub controller: controller::PerSyscall,
    pub fake_id0: fake_id0::PerSyscall,
    pub procfs: procfs::PerSyscall,
    pub sysvipc: sysvipc::PerSyscall,
}

/// Every syscall number some extension needs trapped.
pub fn trapped() -> Vec<i64> {
    [
        android::TRAPPED,
        fake_id0::TRAPPED,
        hidden_files::TRAPPED,
        ioctl::TRAPPED,
        kompat::TRAPPED,
        link2symlink::TRAPPED,
        namespaces::TRAPPED,
        sysvipc::TRAPPED,
    ]
    .concat()
}

/// Before path translation; paths in `sc` are still guest pointers.
pub fn enter_pre(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    android::enter(ctx, t, sc);
    kompat::enter(ctx, t, sc)?;
    if sc.result.is_some() {
        return Ok(());
    }
    namespaces::enter(ctx, t, sc)?;
    if sc.result.is_some() {
        return Ok(());
    }
    netlink::enter(t, sc, t.ext.namespaces.offline)?;
    sysvipc::enter(ctx, t, sc)?;
    if sc.result.is_some() {
        return Ok(());
    }
    ioctl::enter(ctx, t, sc)?;
    if sc.result.is_some() {
        return Ok(());
    }
    camera::enter(ctx, t, sc)?;
    if sc.result.is_some() {
        return Ok(());
    }
    controller::enter(ctx, t, sc)?;
    if sc.result.is_some() {
        return Ok(());
    }
    hidden_files::enter(sc);
    fake_id0::enter_pre(ctx, t, sc)
}

/// After path translation: `sc.paths` holds guest and host paths.
pub fn enter_post(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    sysvipc::enter_post(t, sc)?;
    procfs::enter_post(ctx, t, sc)?;
    namespaces::enter_post(ctx, t, sc)?;
    if sc.result.is_some() {
        return Ok(());
    }
    // Whether the caller may do it, before that is done.
    fake_id0::enter_post(ctx, t, sc)?;
    link2symlink::enter(ctx, t, sc)?;
    controller::enter_post(ctx, t, sc)
}

/// After the kernel ran the syscall (not called for skipped ones). `t.regs.ret()` is the result;
/// set `sc.result` to override it.
pub fn exit(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) {
    ioctl::exit(ctx, t, sc);
    camera::exit(ctx, t, sc);
    sysvipc::exit(ctx, t, sc);
    fake_id0::exit(ctx, t, sc);
    hidden_files::exit(ctx, t, sc);
    namespaces::exit(ctx, t, sc);
    netlink::exit(t, sc);
}

/// A tracee is gone (exited or killed): called by the supervisor before it drops `t`, which is
/// no longer in `ctx.tracees`.
pub fn on_exit(ctx: &mut Ctx, t: &mut Tracee) {
    camera::on_exit(ctx, t);
    namespaces::on_exit(ctx, t);
    sysvipc::on_exit(ctx, t);
}
