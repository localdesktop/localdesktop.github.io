//! Fake root: the guest runs as uid 0 with owners and modes it set kept in `.proot-meta-file.*`
//! meta files next to each file (same format as PRoot's `--root-id`, so existing installs keep
//! their metadata), `set*id`/`get*id` emulated per process, `chown`/`chmod`/`mknod` that the real
//! user can't do recorded instead of failing, and `stat` results showing the recorded owner and
//! mode. Files without a meta file (the rootfs tarball, files the app writes) show as owned by
//! the caller's saved uid/gid, as with PRoot.

mod creds;
mod dac;
mod files;
pub mod ids;
pub mod meta;
mod net;
mod record;
mod stat;

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::arch::nr;
use crate::config::Config;
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::fast;
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

pub use ids::Cred;
pub use meta::{Meta, MetaPath};

/// The real ids the tracer and every tracee run as.
pub struct Global {
    pub real_uid: u32,
    pub real_gid: u32,
}

impl Default for Global {
    fn default() -> Self {
        Global {
            real_uid: unsafe { libc::getuid() },
            real_gid: unsafe { libc::getgid() },
        }
    }
}

#[derive(Clone, Debug)]
pub struct PerTracee {
    pub cred: Cred,
    pub umask: u32,
    /// Modes the DAC override changed for a retried syscall, restored once it ran.
    dac: dac::Pending,
}

impl Default for PerTracee {
    fn default() -> Self {
        PerTracee {
            cred: Cred::default(),
            umask: 0o022,
            dac: dac::Pending::default(),
        }
    }
}

impl PerTracee {
    pub fn child(&self, clone_flags: u64) -> PerTracee {
        let _ = clone_flags;
        PerTracee {
            cred: self.cred.clone(),
            umask: self.umask,
            dac: dac::Pending::default(),
        }
    }
}

/// What the exit side of a syscall has to do.
#[derive(Default, Clone, Debug)]
pub enum PerSyscall {
    #[default]
    None,
    /// A new file: record its mode and owner (see [`files::Create`]).
    Create(files::Create),
    /// Remove the meta file of the unlinked path.
    Unlink,
    /// A symlink or socket was created at path argument `.0`: a meta file left there by an older
    /// file (PRoot's `mv` lost them) is not its own.
    Fresh(usize),
    /// Move the meta file along (`exchange`: `RENAME_EXCHANGE`).
    Rename { exchange: bool },
    /// Rewrite owner and mode in the stat buffer.
    Stat,
    /// Switch to the set-user/group-id program's owner once the exec succeeded.
    Exec(stat::ExecIds),
    /// Turn `EPERM`/`EACCES` into success (for root only unless `always`).
    PermErr { always: bool },
    /// `socket(AF_NETLINK, .., NETLINK_AUDIT)`.
    Audit,
    /// `bind` to a netlink address.
    Uevent,
    /// `getsockopt(SO_PEERCRED)`.
    PeerCred,
}

pub const TRAPPED: &[i64] = &[
    nr::GETUID,
    nr::GETEUID,
    nr::GETGID,
    nr::GETEGID,
    nr::GETRESUID,
    nr::GETRESGID,
    nr::SETUID,
    nr::SETGID,
    nr::SETREUID,
    nr::SETREGID,
    nr::SETRESUID,
    nr::SETRESGID,
    nr::SETFSUID,
    nr::SETFSGID,
    nr::GETGROUPS,
    nr::SETGROUPS,
    nr::UMASK,
    nr::CAPSET,
    nr::SETHOSTNAME,
    nr::SETDOMAINNAME,
    nr::OPENAT,
    nr::OPENAT2,
    nr::MKDIRAT,
    nr::MKNODAT,
    nr::UNLINKAT,
    nr::RENAMEAT,
    nr::RENAMEAT2,
    nr::LINKAT,
    nr::SYMLINKAT,
    nr::FCHMOD,
    nr::FCHMODAT,
    nr::FCHMODAT2,
    nr::FCHOWN,
    nr::FCHOWNAT,
    nr::FACCESSAT,
    nr::FACCESSAT2,
    nr::UTIMENSAT,
    nr::NEWFSTATAT,
    nr::FSTAT,
    nr::STATX,
    nr::EXECVE,
    nr::EXECVEAT,
    nr::CHROOT,
    nr::SETXATTR,
    nr::LSETXATTR,
    nr::FSETXATTR,
    nr::SOCKET,
    nr::GETSOCKOPT,
    nr::SENDMSG,
];

/// Number-only syscalls, fully emulated here (also reached from SIGSYS emulation on Android).
pub fn enter_pre(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    dac::on_enter(t);
    if creds::enter(ctx, t, sc)? {
        return Ok(());
    }
    match sc.nr {
        nr::FSTAT => sc.need_exit = true,
        nr::CAPSET | nr::SETHOSTNAME | nr::SETDOMAINNAME => {
            sc.ext.fake_id0 = PerSyscall::PermErr { always: false };
            sc.need_exit = true;
        }
        nr::SETXATTR | nr::LSETXATTR | nr::FSETXATTR => {
            // An ACL changes the mode, too. Without them, programs use `chmod`.
            if mem::read_cstr(t.pid, sc.args[1], 256)?.starts_with(b"system.posix_acl_") {
                return Err(Errno::ENOTSUP);
            }
            sc.ext.fake_id0 = PerSyscall::PermErr { always: true };
            sc.need_exit = true;
        }
        nr::SOCKET | nr::GETSOCKOPT => net::enter(sc),
        _ => {}
    }
    Ok(())
}

/// Path syscalls, once `sc.paths` holds the host paths.
pub fn enter_post(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    match sc.nr {
        nr::OPENAT | nr::OPENAT2 | nr::MKDIRAT | nr::MKNODAT => files::enter_create(ctx, t, sc),
        nr::UNLINKAT => files::enter_unlink(ctx, t, sc),
        nr::RENAMEAT | nr::RENAMEAT2 => files::enter_rename(ctx, t, sc),
        nr::LINKAT => files::enter_link(ctx, t, sc),
        nr::SYMLINKAT => files::enter_symlink(ctx, t, sc),
        nr::FCHMOD | nr::FCHMODAT | nr::FCHMODAT2 => files::enter_chmod(ctx, t, sc),
        nr::FCHOWN | nr::FCHOWNAT => files::enter_chown(ctx, t, sc),
        nr::FACCESSAT | nr::FACCESSAT2 => files::enter_access(ctx, t, sc),
        nr::UTIMENSAT => files::enter_utimensat(ctx, t, sc),
        nr::NEWFSTATAT | nr::STATX => {
            sc.ext.fake_id0 = PerSyscall::Stat;
            sc.need_exit = true;
            Ok(())
        }
        nr::EXECVE | nr::EXECVEAT => stat::enter_exec(ctx, t, sc),
        nr::CHROOT => chroot(ctx, t, sc),
        nr::SENDMSG => net::enter_sendmsg(ctx, t, sc),
        nr::BIND => {
            files::fresh(ctx, sc, 1);
            net::enter_bind(t, sc);
            Ok(())
        }
        _ => Ok(()),
    }
}

pub fn exit(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) {
    let ret = t.regs.ret();
    let state = std::mem::take(&mut sc.ext.fake_id0);
    let retried = dac::on_exit(t);
    match state {
        PerSyscall::None => {
            if sc.nr == nr::FSTAT {
                stat::exit_stat(ctx, t, sc, ret);
            }
        }
        PerSyscall::Create(c) => files::exit_create(sc, &c, ret),
        PerSyscall::Unlink => files::exit_unlink(sc, ret),
        PerSyscall::Fresh(index) => files::exit_fresh(sc, index, ret),
        PerSyscall::Rename { exchange } => files::exit_rename(ctx, sc, ret, exchange),
        PerSyscall::Stat => stat::exit_stat(ctx, t, sc, ret),
        PerSyscall::Exec(ids) => stat::exit_exec(ctx, t, ids, ret),
        PerSyscall::PermErr { always } => {
            if is_perm_err(ret) && (always || t.ext.fake_id0.cred.is_root()) {
                sc.result = Some(0);
            }
        }
        PerSyscall::Audit => {
            if is_perm_err(ret) && t.ext.fake_id0.cred.is_root() {
                sc.result = Some(-(libc::EPROTONOSUPPORT as i64));
            }
        }
        PerSyscall::Uevent => {
            if ret == -(libc::EINVAL as i64) {
                sc.result = Some(0);
            }
        }
        PerSyscall::PeerCred => net::exit_peercred(ctx, t, sc, ret),
    }
    if ret == -(libc::EACCES as i64) && sc.result.is_none() && !retried {
        dac::retry(ctx, t, sc);
    }
}

/// `chroot` (root only). Into the current root it does nothing. Into a directory no bind lies
/// under, the caller's paths resolve in that directory from then on, without any bind, as with
/// PRoot. Anything else reaches the kernel, which refuses it.
fn chroot(ctx: &Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let Some(p) = sc.path(0) else { return Ok(()) };
    if !t.ext.fake_id0.cred.is_root() {
        return Ok(());
    }
    let host = std::fs::canonicalize(&p.host)?;
    let cfg = ctx.cfg_of(t);
    if host != cfg.rootfs {
        if !std::fs::metadata(&host)?.is_dir() {
            return Err(Errno::ENOTDIR);
        }
        if cfg.binds.iter().any(|b| b.guest.starts_with(&p.guest)) {
            return Ok(());
        }
        let root = Config {
            rootfs: host,
            binds: Vec::new(),
            ..cfg.clone()
        };
        t.root = Some(std::rc::Rc::new(root));
        fast::turn_off(t);
    }
    sc.skip(0);
    Ok(())
}

fn is_perm_err(ret: i64) -> bool {
    ret == -(libc::EPERM as i64) || ret == -(libc::EACCES as i64)
}

/// Host paths inside the rootfs carry meta files; binds elsewhere (`/dev`, `/proc`, shared
/// storage) don't.
pub(crate) fn in_rootfs(ctx: &Ctx, host: &Path) -> bool {
    host.starts_with(&ctx.cfg.rootfs)
}

/// Host path of the file open as `fd` in `t` (`AT_FDCWD`: its cwd). `None` for pipes, sockets,
/// deleted files.
pub(crate) fn fd_host_path(t: &Tracee, fd: i32) -> Option<PathBuf> {
    let link = if fd == libc::AT_FDCWD {
        format!("/proc/{}/cwd", t.pid)
    } else {
        format!("/proc/{}/fd/{}", t.pid, fd)
    };
    let target = std::fs::read_link(link).ok()?;
    let bytes = target.as_os_str().as_bytes();
    (bytes.first() == Some(&b'/') && !bytes.ends_with(b" (deleted)")).then_some(target)
}

/// Host path of the file a syscall operates on: the translated path argument `index`, or the
/// file open as the `fd_index` argument when that path is empty or NULL (`AT_EMPTY_PATH`,
/// `utimensat(fd, NULL)`, `fchmod`).
fn target(t: &Tracee, sc: &Syscall, index: Option<usize>, fd_index: usize) -> Option<PathBuf> {
    if let Some(i) = index {
        if let Some(p) = sc.path(i) {
            // `/proc/<pid>/fd/N` and the like: the file they lead to may have a meta file.
            if p.host.starts_with("/proc") {
                if let Ok(real) = std::fs::canonicalize(&p.host) {
                    return Some(real);
                }
            }
            return Some(p.host.clone());
        }
        let mut first = [0u8; 1];
        if sc.args[i] != 0
            && (crate::mem::read(t.pid, sc.args[i], &mut first).is_err() || first[0] != 0)
        {
            return None;
        }
    }
    fd_host_path(t, sc.args[fd_index] as i32)
}

fn cpath(p: &Path) -> Option<CString> {
    CString::new(p.as_os_str().as_bytes()).ok()
}

fn host_lstat(p: &Path) -> Option<libc::stat> {
    let c = cpath(p)?;
    let mut st = unsafe { std::mem::zeroed::<libc::stat>() };
    (unsafe { libc::lstat(c.as_ptr(), &mut st) } == 0).then_some(st)
}

fn host_chmod(p: &Path, mode: u32) -> bool {
    cpath(p).is_some_and(|c| unsafe { libc::chmod(c.as_ptr(), mode as libc::mode_t) } == 0)
}

fn is_type(mode: u32, kind: libc::mode_t) -> bool {
    mode & libc::S_IFMT == kind
}
