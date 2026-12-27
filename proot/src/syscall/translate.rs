//! Core translation: every syscall that names a path or a Unix socket, plus `execve`, `getcwd`,
//! `chdir`, `readlinkat` and the `/proc` links that would leak host paths.
//!
//! Enter: read each guest path argument, translate it with [`crate::path`], push the host path
//! with [`Syscall::push_cstr`], point the argument at it, and record a [`PathArg`]. Whether the
//! final component is followed depends on the syscall and its flags (`AT_SYMLINK_NOFOLLOW`,
//! `O_NOFOLLOW`, `unlinkat`, `renameat`, `symlinkat` linkpath, `lsetxattr`...). The `target` of
//! `symlinkat` is guest data and is never translated. A NULL or empty path is left to the kernel
//! (`AT_EMPTY_PATH` works on the `dirfd` itself).
//!
//! Exit: `getcwd`, `readlinkat` (and `/proc/<pid>/{exe,cwd,root,fd/N}`), `getsockname`,
//! `getpeername`, `accept`, `accept4`, `recvfrom`, `recvmsg`, `recvmmsg` (AF_UNIX addresses) get
//! their host paths turned back into guest paths. `getcwd` and the emulated `/proc` links are
//! answered at enter without running the syscall, and `readlinkat` only stops at exit when the
//! link's content needs detranslating. `recvmsg` and `recvmmsg` can't be filtered on their
//! `msg_name` in BPF, so every call stops at enter, and at exit only when it asked for an address.

use std::ffi::OsStr;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use crate::arch::nr;
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::ext::{camera, controller, link2symlink, namespaces, netlink};
use crate::path::{self, Follow};
use crate::syscall::{PathArg, Syscall};
use crate::tracee::Tracee;
use crate::{execve, mem};

/// Syscall numbers this module needs trapped.
pub const TRAPPED: &[i64] = &[
    nr::SETXATTR,
    nr::LSETXATTR,
    nr::GETXATTR,
    nr::LGETXATTR,
    nr::LISTXATTR,
    nr::LLISTXATTR,
    nr::REMOVEXATTR,
    nr::LREMOVEXATTR,
    nr::GETCWD,
    nr::INOTIFY_ADD_WATCH,
    nr::MKNODAT,
    nr::MKDIRAT,
    nr::UNLINKAT,
    nr::SYMLINKAT,
    nr::LINKAT,
    nr::RENAMEAT,
    nr::UMOUNT2,
    nr::MOUNT,
    nr::PIVOT_ROOT,
    nr::STATFS,
    nr::TRUNCATE,
    nr::FACCESSAT,
    nr::CHDIR,
    nr::CHROOT,
    nr::FCHMODAT,
    nr::FCHOWNAT,
    nr::OPENAT,
    nr::READLINKAT,
    nr::NEWFSTATAT,
    nr::UTIMENSAT,
    nr::ACCT,
    nr::BIND,
    nr::ACCEPT,
    nr::CONNECT,
    nr::GETSOCKNAME,
    nr::GETPEERNAME,
    nr::EXECVE,
    nr::SWAPON,
    nr::SWAPOFF,
    nr::ACCEPT4,
    nr::FANOTIFY_MARK,
    nr::NAME_TO_HANDLE_AT,
    nr::RENAMEAT2,
    nr::EXECVEAT,
    nr::STATX,
    nr::OPEN_TREE,
    nr::MOVE_MOUNT,
    nr::FSPICK,
    nr::OPENAT2,
    nr::FACCESSAT2,
    nr::MOUNT_SETATTR,
    nr::FCHMODAT2,
    nr::SETXATTRAT,
    nr::GETXATTRAT,
    nr::LISTXATTRAT,
    nr::REMOVEXATTRAT,
    nr::OPEN_TREE_ATTR,
    nr::FILE_GETATTR,
    nr::FILE_SETATTR,
    nr::SENDMSG,
    nr::RECVMSG,
    nr::RECVMMSG,
    nr::SENDMMSG,
];

/// `sendto`/`recvfrom` run for every `send`/`recv` (Wayland, X11, TCP), so they are
/// only trapped when their address argument is not NULL.
pub const TRAPPED_WITH_ADDRESS: &[(i64, usize)] = &[(nr::SENDTO, 4), (nr::RECVFROM, 4)];

/// What [`exit`] has to fix, decided at enter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Exit {
    #[default]
    None,
    /// `readlinkat`: the link content holds a host path.
    Readlink,
    /// A `sockaddr` the kernel fills: its guest address, the address of its length, and the
    /// buffer size the guest gave.
    SockAddr { addr: u64, len_ptr: u64, max: u32 },
    /// `recvmmsg`: the `msg_name` buffers of the vector at `vec`, with their sizes.
    MsgNames { vec: u64, names: Vec<(u64, u32)> },
    /// `sendmmsg` sent the copy at `copy` of the guest's vector at `vec`: the `msg_len` the
    /// kernel wrote go back to the guest's.
    MsgLens { vec: u64, copy: u64 },
    /// `bind` of a long name in the tracer's temporary directory, moved in place on success.
    Bind(path::socket::PendingBind),
    /// `unlinkat` of a socket whose host path is too long for `sun_path`: its names in the
    /// tracer's temporary directory go too.
    Unlinked(PathBuf),
    /// `statfs` below `/dev/shm`: report tmpfs, as glibc and PRoot expect.
    StatfsShm,
    /// A `statx` the host policy refused, run as `newfstatat` into this scratch `struct stat`:
    /// the guest's `struct statx` is filled from it.
    StatxFromStat(u64),
}

const AT_SYMLINK_NOFOLLOW: u64 = 0x100;
const AT_SYMLINK_FOLLOW: u64 = 0x400;
const IN_DONT_FOLLOW: u64 = 0x0200_0000;
const FAN_MARK_DONT_FOLLOW: u64 = 0x4;
const UMOUNT_NOFOLLOW: u64 = 0x8;
const FSPICK_SYMLINK_NOFOLLOW: u64 = 0x2;
const MOVE_MOUNT_F_SYMLINKS: u64 = 0x1;
const MOVE_MOUNT_T_SYMLINKS: u64 = 0x10;

const TMPFS_MAGIC: u32 = 0x0102_1994;

const AF_UNIX: u16 = 1;
const SUN_PATH: usize = path::socket::SUN_PATH;
const SOCKADDR_UN: usize = 2 + SUN_PATH;
/// `struct msghdr` on arm64: `msg_name` at 0, `msg_namelen` at 8.
const MSGHDR: usize = 56;
/// `struct mmsghdr`: a `msghdr` then `msg_len`, padded.
const MMSGHDR: usize = 64;
/// `UIO_MAXIOV`: the kernel handles at most this many messages per call.
const MAX_MMSG: usize = 1024;

/// How a path argument treats a symlink in its last component.
#[derive(Clone, Copy)]
enum Rule {
    Follow,
    NoFollow,
    /// The syscall acts on the name in its parent directory: see [`Follow::Parent`].
    Parent,
    /// Not followed when argument `.0` has any bit of `.1`.
    NoFollowIf(usize, u64),
    /// Followed only when argument `.0` has any bit of `.1`.
    FollowIf(usize, u64),
    /// `openat` flags in argument `.0`: `O_NOFOLLOW` or `O_CREAT | O_EXCL` don't follow.
    Open(usize),
}

/// A path argument: index of its `dirfd` (none: relative to the cwd), of the path, and its rule.
#[derive(Clone, Copy)]
struct Arg(Option<usize>, usize, Rule);

fn path_args(sysnum: i64) -> &'static [Arg] {
    use Rule::*;
    const AT: Rule = NoFollowIf(3, AT_SYMLINK_NOFOLLOW);
    const AT2: Rule = NoFollowIf(2, AT_SYMLINK_NOFOLLOW);
    match sysnum {
        nr::SETXATTR | nr::GETXATTR | nr::LISTXATTR | nr::REMOVEXATTR => &[Arg(None, 0, Follow)],
        nr::LSETXATTR | nr::LGETXATTR | nr::LLISTXATTR | nr::LREMOVEXATTR => {
            &[Arg(None, 0, NoFollow)]
        }
        nr::INOTIFY_ADD_WATCH => &[Arg(None, 1, NoFollowIf(2, IN_DONT_FOLLOW))],
        nr::MKNODAT | nr::MKDIRAT | nr::UNLINKAT => &[Arg(Some(0), 1, Parent)],
        nr::SYMLINKAT => &[Arg(Some(1), 2, Parent)],
        nr::LINKAT => &[
            Arg(Some(0), 1, FollowIf(4, AT_SYMLINK_FOLLOW)),
            Arg(Some(2), 3, Parent),
        ],
        nr::RENAMEAT | nr::RENAMEAT2 => &[Arg(Some(0), 1, Parent), Arg(Some(2), 3, Parent)],
        nr::FILE_GETATTR | nr::FILE_SETATTR => {
            &[Arg(Some(0), 1, NoFollowIf(4, AT_SYMLINK_NOFOLLOW))]
        }
        nr::UMOUNT2 => &[Arg(None, 0, NoFollowIf(1, UMOUNT_NOFOLLOW))],
        nr::PIVOT_ROOT => &[Arg(None, 0, Follow), Arg(None, 1, Follow)],
        nr::TRUNCATE | nr::CHDIR | nr::CHROOT | nr::ACCT | nr::SWAPON | nr::SWAPOFF => {
            &[Arg(None, 0, Follow)]
        }
        nr::FACCESSAT | nr::FCHMODAT => &[Arg(Some(0), 1, Follow)],
        nr::FCHOWNAT => &[Arg(Some(0), 1, NoFollowIf(4, AT_SYMLINK_NOFOLLOW))],
        nr::OPENAT => &[Arg(Some(0), 1, Open(2))],
        nr::NEWFSTATAT | nr::UTIMENSAT | nr::FACCESSAT2 | nr::FCHMODAT2 => &[Arg(Some(0), 1, AT)],
        nr::STATX
        | nr::OPEN_TREE
        | nr::OPEN_TREE_ATTR
        | nr::MOUNT_SETATTR
        | nr::SETXATTRAT
        | nr::GETXATTRAT
        | nr::LISTXATTRAT
        | nr::REMOVEXATTRAT => &[Arg(Some(0), 1, AT2)],
        nr::NAME_TO_HANDLE_AT => &[Arg(Some(0), 1, FollowIf(4, AT_SYMLINK_FOLLOW))],
        nr::FANOTIFY_MARK => &[Arg(Some(3), 4, NoFollowIf(1, FAN_MARK_DONT_FOLLOW))],
        nr::FSPICK => &[Arg(Some(0), 1, NoFollowIf(2, FSPICK_SYMLINK_NOFOLLOW))],
        nr::MOVE_MOUNT => &[
            Arg(Some(0), 1, FollowIf(4, MOVE_MOUNT_F_SYMLINKS)),
            Arg(Some(2), 3, FollowIf(4, MOVE_MOUNT_T_SYMLINKS)),
        ],
        _ => &[],
    }
}

fn follow(rule: Rule, sc: &Syscall) -> Follow {
    let yes = match rule {
        Rule::Follow => true,
        Rule::NoFollow => false,
        Rule::Parent => return Follow::Parent,
        Rule::NoFollowIf(i, bits) => sc.arg(i) & bits == 0,
        Rule::FollowIf(i, bits) => sc.arg(i) & bits != 0,
        Rule::Open(i) => open_follows(sc.arg(i)),
    };
    if yes {
        Follow::Yes
    } else {
        Follow::No
    }
}

fn open_follows(flags: u64) -> bool {
    let creat_excl = (libc::O_CREAT | libc::O_EXCL) as u64;
    flags & libc::O_NOFOLLOW as u64 == 0 && flags & creat_excl != creat_excl
}

pub fn enter(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    match sc.new_nr {
        nr::EXECVE | nr::EXECVEAT => execve::enter(ctx, t, sc),
        nr::GETCWD => getcwd(ctx, t, sc),
        nr::READLINKAT => readlinkat(ctx, t, sc),
        nr::OPENAT2 => openat2(ctx, t, sc),
        nr::STATFS => statfs(ctx, t, sc),
        nr::MOUNT => mount(ctx, t, sc),
        nr::BIND | nr::CONNECT => sockaddr_arg(ctx, t, sc, 1, 2, sc.new_nr == nr::BIND),
        nr::SENDTO => sockaddr_arg(ctx, t, sc, 4, 5, false),
        nr::SENDMSG => sendmsg(ctx, t, sc),
        nr::ACCEPT | nr::ACCEPT4 | nr::GETSOCKNAME | nr::GETPEERNAME => {
            want_sockaddr(t, sc, sc.arg(1), sc.arg(2));
            Ok(())
        }
        nr::RECVFROM => {
            want_sockaddr(t, sc, sc.arg(4), sc.arg(5));
            Ok(())
        }
        nr::RECVMSG => {
            recvmsg(t, sc);
            Ok(())
        }
        nr::RECVMMSG => {
            recvmmsg(t, sc);
            Ok(())
        }
        nr::SENDMMSG => sendmmsg(ctx, t, sc),
        sysnum => {
            for &Arg(dirfd, index, rule) in path_args(sysnum) {
                translate_arg(ctx, t, sc, dirfd, index, follow(rule, sc))?;
            }
            if sysnum == nr::UNLINKAT {
                if let Some(host) = sc
                    .path(1)
                    .map(|p| &p.host)
                    .filter(|h| path::socket::has_names(h))
                {
                    sc.translate = Exit::Unlinked(host.clone());
                    sc.need_exit = true;
                }
            }
            Ok(())
        }
    }
}

pub fn exit(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) {
    if sc.nr == nr::EXECVE || sc.nr == nr::EXECVEAT {
        execve::exit(ctx, t, sc);
        return;
    }
    match std::mem::take(&mut sc.translate) {
        Exit::None => {}
        Exit::Readlink => readlink_exit(ctx, t, sc),
        Exit::SockAddr { addr, len_ptr, max } => sockaddr_exit(ctx, t, addr, len_ptr, max),
        Exit::MsgNames { vec, names } => {
            let n = usize::try_from(t.regs.ret()).unwrap_or(0).min(names.len());
            for (i, &(addr, max)) in names[..n].iter().enumerate() {
                if addr != 0 {
                    sockaddr_exit(ctx, t, addr, vec + (i * MMSGHDR) as u64 + 8, max);
                }
            }
        }
        Exit::MsgLens { vec, copy } => {
            let n = usize::try_from(t.regs.ret()).unwrap_or(0);
            for i in 0..n.min(MAX_MMSG) {
                let off = (i * MMSGHDR + MSGHDR) as u64;
                if let Ok(len) = mem::read_pod::<u32>(t.pid, copy + off) {
                    let _ = mem::write_pod(t.pid, vec + off, &len);
                }
            }
        }
        Exit::Bind(pending) => {
            if t.regs.ret() == 0 {
                path::socket::finish_bind(&pending);
            }
        }
        Exit::Unlinked(host) => {
            if t.regs.ret() == 0 {
                path::socket::forget(&ctx.cfg, &host);
            }
        }
        Exit::StatfsShm => {
            if t.regs.ret() == 0 {
                let _ = mem::write_pod(t.pid, sc.args[1], &TMPFS_MAGIC);
            }
        }
        Exit::StatxFromStat(stat) => {
            if t.regs.ret() == 0 {
                let mut st = [0u8; 128];
                let statx = mem::read(t.pid, stat, &mut st).map(|()| statx_from_stat(&st));
                if statx
                    .and_then(|x| mem::write(t.pid, sc.args[4], &x))
                    .is_err()
                {
                    sc.result = Some(Errno::EFAULT.ret());
                }
            }
        }
    }
}

/// Turns a translated `openat2` into `openat`: its `resolve` flags are dealt with by then.
pub fn openat2_as_openat(t: &Tracee, sc: &mut Syscall) -> Result<()> {
    let [flags, mode] = mem::read_pod::<[u64; 2]>(t.pid, sc.new_args[2])?;
    sc.new_nr = nr::OPENAT;
    sc.set_arg(2, flags);
    sc.set_arg(3, mode);
    Ok(())
}

/// Runs a `statx` as `newfstatat` (Android 8 and 9 refuse `statx`); see [`Exit::StatxFromStat`].
pub fn statx_as_stat(t: &Tracee, sc: &mut Syscall) -> Result<()> {
    const AT_NO_AUTOMOUNT: u64 = 0x800;
    let flags = sc.arg(2) & (AT_SYMLINK_NOFOLLOW | AT_NO_AUTOMOUNT | libc::AT_EMPTY_PATH as u64);
    let stat = sc.push(t.pid, &[0u8; 128])?;
    sc.new_nr = nr::NEWFSTATAT;
    sc.new_args = [sc.arg(0), sc.arg(1), stat, flags, 0, 0];
    sc.translate = Exit::StatxFromStat(stat);
    sc.need_exit = true;
    Ok(())
}

/// `struct statx` (`STATX_BASIC_STATS`) from an arm64 `struct stat`.
fn statx_from_stat(st: &[u8; 128]) -> [u8; 256] {
    let u32_at = |o: usize| u32::from_ne_bytes(st[o..o + 4].try_into().unwrap());
    let u64_at = |o: usize| u64::from_ne_bytes(st[o..o + 8].try_into().unwrap());
    let mut x = [0u8; 256];
    let mut put = |o: usize, v: &[u8]| x[o..o + v.len()].copy_from_slice(v);
    put(0, &0x7ffu32.to_ne_bytes());
    put(4, &u32_at(56).to_ne_bytes());
    put(16, &u32_at(20).to_ne_bytes());
    put(20, &u32_at(24).to_ne_bytes());
    put(24, &u32_at(28).to_ne_bytes());
    put(28, &(u32_at(16) as u16).to_ne_bytes());
    put(32, &u64_at(8).to_ne_bytes());
    put(40, &u64_at(48).to_ne_bytes());
    put(48, &u64_at(64).to_ne_bytes());
    for (to, from) in [(64, 72), (96, 104), (112, 88)] {
        put(to, &u64_at(from).to_ne_bytes());
        put(to + 8, &(u64_at(from + 8) as u32).to_ne_bytes());
    }
    let (rdev, dev) = (u64_at(32) as libc::dev_t, u64_at(0) as libc::dev_t);
    put(128, &libc::major(rdev).to_ne_bytes());
    put(132, &libc::minor(rdev).to_ne_bytes());
    put(136, &libc::major(dev).to_ne_bytes());
    put(140, &libc::minor(dev).to_ne_bytes());
    x
}

/// Translates the path in argument `index` (relative to the `dirfd` in argument `dirfd`) and
/// points the argument at the host path. NULL and empty paths are left to the kernel.
fn translate_arg(
    ctx: &Ctx,
    t: &Tracee,
    sc: &mut Syscall,
    dirfd: Option<usize>,
    index: usize,
    follow: Follow,
) -> Result<()> {
    let ptr = sc.arg(index);
    if ptr == 0 {
        return Ok(());
    }
    let raw = mem::read_path(t.pid, ptr)?;
    if raw.as_os_str().is_empty() {
        return Ok(());
    }
    let dirfd = match dirfd {
        Some(i) if !raw.is_absolute() => sc.arg(i) as i32,
        _ => libc::AT_FDCWD,
    };
    let (guest, mut host) = path::translate(ctx, t, dirfd, &raw, follow)?;
    let cfg = ctx.cfg_of(t);
    if sc.nr == nr::OPENAT && guest == Path::new("/dev") && camera::is_bound(cfg) {
        host = cfg.rootfs.join("dev");
    }
    if sc.nr == nr::OPENAT {
        host = controller::listed(cfg, &guest).unwrap_or(host);
    }
    set_path(
        t,
        sc,
        PathArg {
            index,
            dirfd,
            guest_raw: raw,
            guest,
            host,
        },
    )
}

fn set_path(t: &Tracee, sc: &mut Syscall, arg: PathArg) -> Result<()> {
    let addr = sc.push_cstr(t.pid, arg.host.as_os_str().as_bytes())?;
    sc.set_arg(arg.index, addr);
    sc.paths.push(arg);
    Ok(())
}

fn getcwd(ctx: &Ctx, t: &Tracee, sc: &mut Syscall) -> Result<()> {
    let cwd = path::guest_cwd(ctx, t)?;
    let mut buf = cwd.as_os_str().as_bytes().to_vec();
    buf.push(0);
    if (sc.arg(1) as usize) < buf.len() {
        return Err(Errno(libc::ERANGE));
    }
    mem::write(t.pid, sc.arg(0), &buf).map_err(|_| Errno::EFAULT)?;
    sc.skip(buf.len() as i64);
    Ok(())
}

fn readlinkat(ctx: &Ctx, t: &Tracee, sc: &mut Syscall) -> Result<()> {
    let ptr = sc.arg(1);
    if ptr == 0 {
        return Ok(());
    }
    let raw = mem::read_path(t.pid, ptr)?;
    if raw.as_os_str().is_empty() {
        sc.translate = Exit::Readlink;
        sc.need_exit = true;
        return Ok(());
    }
    let dirfd = if raw.is_absolute() {
        libc::AT_FDCWD
    } else {
        sc.arg(0) as i32
    };
    let (guest, host) = path::translate(ctx, t, dirfd, &raw, Follow::No)?;
    if let Some(target) = path::emulated_link(ctx, t, &guest)? {
        return emulate_readlink(t, sc, &target);
    }
    let needs_exit = path::read_link(&host)
        .is_ok_and(|target| path::detranslate_link(ctx.cfg_of(t), &host, &target).is_some());
    set_path(
        t,
        sc,
        PathArg {
            index: 1,
            dirfd,
            guest_raw: raw,
            guest,
            host,
        },
    )?;
    if needs_exit {
        sc.translate = Exit::Readlink;
        sc.need_exit = true;
    }
    Ok(())
}

/// Answers `readlinkat` with `target` without running it.
fn emulate_readlink(t: &Tracee, sc: &mut Syscall, target: &[u8]) -> Result<()> {
    let size = sc.arg(3) as i32;
    if size <= 0 {
        return Err(Errno::EINVAL);
    }
    let n = target.len().min(size as usize);
    mem::write(t.pid, sc.arg(2), &target[..n]).map_err(|_| Errno::EFAULT)?;
    sc.skip(n as i64);
    Ok(())
}

fn readlink_exit(ctx: &Ctx, t: &Tracee, sc: &mut Syscall) {
    let Ok(len) = usize::try_from(t.regs.ret()) else {
        return;
    };
    let (buf, size) = (sc.args[2], sc.args[3] as u32 as usize);
    let referrer = match sc.path(1) {
        Some(p) => p.host.clone(),
        None => match path::read_link(Path::new(&format!(
            "/proc/{}/fd/{}",
            t.pid, sc.args[0] as i32
        ))) {
            Ok(v) => PathBuf::from(OsStr::from_bytes(&v)),
            Err(_) => return,
        },
    };
    let target = if len < size {
        let mut v = vec![0; len];
        if mem::read(t.pid, buf, &mut v).is_err() {
            return;
        }
        v
    } else {
        match path::read_link(&referrer) {
            Ok(v) => v,
            Err(_) => return,
        }
    };
    let opened = link2symlink::opened_name(ctx, t, Path::new(OsStr::from_bytes(&target)));
    let Some(mut new) = opened
        .map(|name| name.into_os_string().into_vec())
        .or_else(|| path::detranslate_link(ctx.cfg_of(t), &referrer, &target))
    else {
        return;
    };
    new.truncate(size);
    let n = new.len();
    // Don't leave the end of a longer host path behind it: glycin (the image loader of GTK) zeroes
    // its buffer and reads up to the first zero.
    new.resize(n.max(len), 0);
    if mem::write(t.pid, buf, &new).is_ok() {
        sc.result = Some(n as i64);
    }
}

/// `openat2`. The `RESOLVE_*` constraints are applied while translating (see
/// [`path::translate_resolve`]); the kernel gets the host path without them, as it crosses
/// mounts and directories the guest doesn't see.
fn openat2(ctx: &Ctx, t: &Tracee, sc: &mut Syscall) -> Result<()> {
    let (how_ptr, size) = (sc.arg(2), sc.arg(3) as usize);
    // Smaller than `struct open_how` v0 or larger than a page: the kernel refuses it first.
    if how_ptr == 0 || !(24..=4096).contains(&size) {
        return Ok(());
    }
    let mut how = vec![0u8; size];
    mem::read(t.pid, how_ptr, &mut how)?;
    let word = |off: usize| u64::from_ne_bytes(how[off..off + 8].try_into().unwrap());
    let (flags, resolve) = (word(0), word(16));
    if resolve & (path::RESOLVE_BENEATH | path::RESOLVE_IN_ROOT)
        == path::RESOLVE_BENEATH | path::RESOLVE_IN_ROOT
    {
        return Err(Errno::EINVAL);
    }
    let ptr = sc.arg(1);
    let raw = if ptr == 0 {
        PathBuf::new()
    } else {
        mem::read_path(t.pid, ptr)?
    };
    if raw.as_os_str().is_empty() {
        return Ok(());
    }
    let follow = if open_follows(flags) {
        Follow::Yes
    } else {
        Follow::No
    };
    let scoped = resolve & (path::RESOLVE_BENEATH | path::RESOLVE_IN_ROOT) != 0;
    let dirfd = if raw.is_absolute() && !scoped {
        libc::AT_FDCWD
    } else {
        sc.arg(0) as i32
    };
    let (guest, host) = path::translate_resolve(ctx, t, dirfd, &raw, follow, resolve)?;
    set_path(
        t,
        sc,
        PathArg {
            index: 1,
            dirfd,
            guest_raw: raw,
            guest,
            host,
        },
    )?;
    let emulated = path::RESOLVE_BENEATH | path::RESOLVE_IN_ROOT | path::RESOLVE_NO_XDEV;
    if resolve & emulated != 0 {
        how[16..24].copy_from_slice(&(resolve & !emulated).to_ne_bytes());
        let addr = sc.push(t.pid, &how)?;
        sc.set_arg(2, addr);
    }
    Ok(())
}

fn statfs(ctx: &Ctx, t: &Tracee, sc: &mut Syscall) -> Result<()> {
    translate_arg(ctx, t, sc, None, 0, Follow::Yes)?;
    if sc
        .path(0)
        .is_some_and(|p| path::under(b"/dev/shm", p.guest.as_os_str().as_bytes()).is_some())
    {
        sc.translate = Exit::StatfsShm;
        sc.need_exit = true;
    }
    Ok(())
}

fn mount(ctx: &Ctx, t: &Tracee, sc: &mut Syscall) -> Result<()> {
    // `MS_REMOUNT | MS_BIND`: the source is a path only for a new bind.
    if sc.arg(3) & 0x1020 == 0x1000 {
        translate_arg(ctx, t, sc, None, 0, Follow::Yes)?;
    }
    translate_arg(ctx, t, sc, None, 1, Follow::Yes)
}

/// The path of a named (not abstract, not unnamed) AF_UNIX address.
fn unix_path(addr: &[u8]) -> Option<&[u8]> {
    if addr.len() <= 2 || u16::from_ne_bytes([addr[0], addr[1]]) != AF_UNIX {
        return None;
    }
    let p = &addr[2..];
    let p = &p[..p.iter().position(|&c| c == 0).unwrap_or(p.len())];
    (!p.is_empty()).then_some(p)
}

/// Translates the AF_UNIX address of `len` bytes at `addr` (argument `index`); returns the
/// pushed host address and its length, or `None` when it isn't a named Unix address.
fn translate_sockaddr(
    ctx: &Ctx,
    t: &Tracee,
    sc: &mut Syscall,
    index: usize,
    addr: u64,
    len: u64,
    bind: bool,
) -> Result<Option<(u64, u32)>> {
    let len = len as u32 as usize;
    if !bind {
        namespaces::check_address(t, addr, len)?;
    }
    if addr == 0 || len <= 2 || len > SOCKADDR_UN {
        return Ok(None);
    }
    let mut buf = [0u8; SOCKADDR_UN];
    mem::read(t.pid, addr, &mut buf[..len])?;
    let Some(user) = unix_path(&buf[..len]) else {
        return Ok(None);
    };
    let user = PathBuf::from(OsStr::from_bytes(user));
    // bind() creates the socket file: a symlink in its place is not followed.
    let follow = if bind { Follow::Parent } else { Follow::Yes };
    let (guest, host) = path::translate(ctx, t, libc::AT_FDCWD, &user, follow)?;
    let (sun, pending) = path::socket::sun_path(&ctx.cfg, &host, bind)?;
    if let Some(p) = pending {
        sc.translate = Exit::Bind(p);
        sc.need_exit = true;
    }
    let h = sun.as_os_str().as_bytes();
    let mut out = [0u8; SOCKADDR_UN];
    out[..2].copy_from_slice(&AF_UNIX.to_ne_bytes());
    out[2..2 + h.len()].copy_from_slice(h);
    let new_len = (2 + h.len() + 1).min(SOCKADDR_UN);
    let new_addr = sc.push(t.pid, &out[..new_len])?;
    sc.paths.push(PathArg {
        index,
        dirfd: libc::AT_FDCWD,
        guest_raw: user,
        guest,
        host,
    });
    Ok(Some((new_addr, new_len as u32)))
}

fn sockaddr_arg(
    ctx: &Ctx,
    t: &Tracee,
    sc: &mut Syscall,
    a: usize,
    l: usize,
    bind: bool,
) -> Result<()> {
    if let Some((addr, len)) = translate_sockaddr(ctx, t, sc, a, sc.arg(a), sc.arg(l), bind)? {
        sc.set_arg(a, addr);
        sc.set_arg(l, len as u64);
    }
    Ok(())
}

fn read_msghdr(t: &Tracee, msg: u64) -> Option<[u8; MSGHDR]> {
    let mut hdr = [0u8; MSGHDR];
    (msg != 0 && mem::read(t.pid, msg, &mut hdr).is_ok()).then_some(hdr)
}

fn msg_name(hdr: &[u8; MSGHDR]) -> (u64, u32) {
    let name = u64::from_ne_bytes(hdr[0..8].try_into().unwrap());
    let len = u32::from_ne_bytes(hdr[8..12].try_into().unwrap());
    (name, len)
}

fn sendmsg(ctx: &Ctx, t: &Tracee, sc: &mut Syscall) -> Result<()> {
    let Some(mut hdr) = read_msghdr(t, sc.arg(1)) else {
        return Ok(());
    };
    let (name, len) = msg_name(&hdr);
    if let Some((addr, len)) = translate_sockaddr(ctx, t, sc, 1, name, len as u64, false)? {
        hdr[0..8].copy_from_slice(&addr.to_ne_bytes());
        hdr[8..12].copy_from_slice(&len.to_ne_bytes());
        let msg = sc.push(t.pid, &hdr)?;
        sc.set_arg(1, msg);
    }
    Ok(())
}

fn recvmsg(t: &Tracee, sc: &mut Syscall) {
    let msg = sc.arg(1);
    if let Some(hdr) = read_msghdr(t, msg) {
        let (name, max) = msg_name(&hdr);
        if name != 0 {
            sc.translate = Exit::SockAddr {
                addr: name,
                len_ptr: msg + 8,
                max,
            };
            sc.need_exit = true;
        }
    }
}

fn read_mmsg(t: &Tracee, vec: u64, vlen: u64) -> Option<Vec<u8>> {
    let n = (vlen as usize).min(MAX_MMSG);
    let mut buf = vec![0u8; n * MMSGHDR];
    (vec != 0 && n > 0 && mem::read(t.pid, vec, &mut buf).is_ok()).then_some(buf)
}

fn recvmmsg(t: &Tracee, sc: &mut Syscall) {
    let vec = sc.arg(1);
    let Some(buf) = read_mmsg(t, vec, sc.arg(2)) else {
        return;
    };
    let names: Vec<(u64, u32)> = buf
        .as_chunks::<MMSGHDR>()
        .0
        .iter()
        .map(|m| msg_name(m[..MSGHDR].try_into().unwrap()))
        .collect();
    if names.iter().any(|&(addr, _)| addr != 0) {
        sc.translate = Exit::MsgNames { vec, names };
        sc.need_exit = true;
    }
}

fn sendmmsg(ctx: &Ctx, t: &Tracee, sc: &mut Syscall) -> Result<()> {
    let vec = sc.arg(1);
    let Some(mut buf) = read_mmsg(t, vec, sc.arg(2)) else {
        return Ok(());
    };
    let mut changed = false;
    for m in buf.as_chunks_mut::<MMSGHDR>().0 {
        let (name, len) = msg_name(m[..MSGHDR].try_into().unwrap());
        if let Some((addr, len)) = translate_sockaddr(ctx, t, sc, 1, name, len as u64, false)? {
            m[0..8].copy_from_slice(&addr.to_ne_bytes());
            m[8..12].copy_from_slice(&len.to_ne_bytes());
            changed = true;
        }
    }
    if changed {
        let copy = sc.push(t.pid, &buf)?;
        sc.set_arg(1, copy);
        sc.translate = Exit::MsgLens { vec, copy };
        sc.need_exit = true;
    }
    Ok(())
}

/// Asks for the exit stop to detranslate the address the kernel writes at `addr`, whose length
/// is at `len_ptr` (in: buffer size, out: address size).
fn want_sockaddr(t: &Tracee, sc: &mut Syscall, addr: u64, len_ptr: u64) {
    if addr == 0 || len_ptr == 0 {
        return;
    }
    if let Ok(max) = mem::read_pod::<u32>(t.pid, len_ptr) {
        sc.translate = Exit::SockAddr { addr, len_ptr, max };
        sc.need_exit = true;
    }
}

fn sockaddr_exit(ctx: &Ctx, t: &Tracee, addr: u64, len_ptr: u64, max: u32) {
    if t.regs.ret() < 0 {
        return;
    }
    let Ok(len) = mem::read_pod::<u32>(t.pid, len_ptr) else {
        return;
    };
    let n = (len.min(max) as usize).min(SOCKADDR_UN);
    let mut buf = [0u8; SOCKADDR_UN];
    if n <= 2 || mem::read(t.pid, addr, &mut buf[..n]).is_err() {
        return;
    }
    if let Some(address) = netlink::address(&buf[..n]) {
        let _ = mem::write(t.pid, addr, &address[..n.min(address.len())]);
        let _ = mem::write_pod(t.pid, len_ptr, &(address.len() as u32));
        return;
    }
    let Some(host) = unix_path(&buf[..n]) else {
        return;
    };
    let Some(guest) = path::to_guest(
        ctx.cfg_of(t),
        &path::socket::long_path(&ctx.cfg, Path::new(OsStr::from_bytes(host))),
    ) else {
        return;
    };
    let g = guest.as_os_str().as_bytes();
    if g == host {
        return;
    }
    let mut out = [0u8; SOCKADDR_UN];
    out[..2].copy_from_slice(&buf[..2]);
    let k = g.len().min(SUN_PATH);
    out[2..2 + k].copy_from_slice(&g[..k]);
    let full = 2 + g.len() + 1;
    let w = full.min(max as usize).min(SOCKADDR_UN);
    if mem::write(t.pid, addr, &out[..w]).is_ok() {
        let _ = mem::write_pod(t.pid, len_ptr, &(full as u32));
    }
}
