//! The namespaces that Android's kernels are built without, for programs that put others or parts
//! of themselves in a sandbox: bubblewrap, Chromium, Firefox. The kernel is never asked for one.
//!
//! - User: the caller becomes root of the ones it makes. Ids stay what they are.
//! - Mount: what is mounted are [`Bind`]s in a [`Config`] of the caller's own.
//! - Process ids: only the first process has another one, 1. When it ends, all others do.
//! - Network: only this device can be reached.
//! - Host name, IPC and cgroup: nothing changes.
//!
//! Other processes of the user stay visible, and loopback is shared with them.

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::Permissions;
use std::net::Ipv6Addr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::arch::nr;
use crate::config::{Bind, Config};
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::ext::fake_id0::fd_host_path;
use crate::mem;
use crate::path;
use crate::syscall::{PathArg, Syscall};
use crate::tracee::Tracee;

pub const TRAPPED: &[i64] = &[nr::GETPID, nr::SETNS, nr::UNSHARE];

const NEWNS: u32 = libc::CLONE_NEWNS as u32;
const NEWUSER: u32 = libc::CLONE_NEWUSER as u32;
const NEWPID: u32 = libc::CLONE_NEWPID as u32;
const NEWNET: u32 = libc::CLONE_NEWNET as u32;
/// The flags of `clone` and `unshare` that ask for a namespace.
pub const FLAGS: [u32; 7] = [
    NEWNS,
    NEWUSER,
    NEWPID,
    NEWNET,
    libc::CLONE_NEWUTS as u32,
    libc::CLONE_NEWIPC as u32,
    libc::CLONE_NEWCGROUP as u32,
];
/// The `ioctl` that asks for the number of a network interface.
pub const SIOCGIFINDEX: u32 = 0x8933;

const MS_RDONLY: u64 = 1;
const MS_REMOUNT: u64 = 0x20;
const MS_BIND: u64 = 0x1000;
const MS_REC: u64 = 0x4000;
/// `MS_UNBINDABLE | MS_PRIVATE | MS_SLAVE | MS_SHARED`.
const MS_PROPAGATION: u64 = 0x1e_0000;
const AT_RECURSIVE: u64 = 0x8000;

#[derive(Clone, Debug, Default)]
pub struct PerTracee {
    /// Root of its namespaces.
    root: bool,
    offline: bool,
    pids: Option<Rc<Pids>>,
    /// For the children, after `unshare`.
    next_pids: Option<Rc<Pids>>,
    /// See [`opened`].
    files: HashMap<i32, (PathBuf, PathBuf)>,
}

/// A namespace of process ids.
#[derive(Debug, Default)]
struct Pids {
    first: Cell<i32>,
    outer: Option<Rc<Pids>>,
}

impl PerTracee {
    fn unshare(&mut self, flags: u32) {
        self.root |= flags & (NEWUSER | NEWNS) != 0;
        self.offline |= flags & NEWNET != 0;
        if flags & NEWPID != 0 {
            self.next_pids = Some(Rc::new(Pids {
                first: Cell::default(),
                outer: self.pids.clone(),
            }));
        }
    }

    pub fn child(&self, pid: i32, clone_flags: u64) -> PerTracee {
        let mut child = self.clone();
        child.unshare(clone_flags as u32);
        if clone_flags & libc::CLONE_THREAD as u64 == 0 {
            if let Some(pids) = child.next_pids.take() {
                if pids.first.get() == 0 {
                    pids.first.set(pid);
                }
                child.pids = Some(pids);
            }
        }
        child
    }

    /// The first process of its namespace, 0 without one.
    fn first(&self) -> i32 {
        self.pids.as_ref().map_or(0, |it| it.first.get())
    }

    /// What process `tgid`, the caller, takes for its number.
    pub fn pid(&self, tgid: i32) -> i32 {
        if self.first() == tgid {
            1
        } else {
            tgid
        }
    }

    fn drop_root(&mut self) {
        self.root = false;
        self.forget_files();
    }

    /// For a new root, where they have other paths, if any.
    pub fn forget_files(&mut self) {
        self.files.clear();
    }
}

/// Whether `t` may change its root, and make namespaces without one for users.
pub fn is_root(t: &Tracee) -> bool {
    t.ext.namespaces.root || t.ext.fake_id0.cred.is_root()
}

/// The guest and host path that `t` opened `fd` by while it is root of a namespace. The host path
/// alone doesn't tell where in the guest that was, once it is mounted in several places.
pub fn opened(t: &Tracee, fd: i32) -> Option<&(PathBuf, PathBuf)> {
    let it = t.ext.namespaces.files.get(&fd)?;
    (fd_host_path(t, fd)? == it.1).then_some(it)
}

/// The files of a mounted `tmpfs`.
#[derive(Debug)]
pub struct Folder(PathBuf);

impl Folder {
    const PREFIX: &str = ".ldproot-tmpfs-";

    fn new(tmp_dir: &Path) -> Result<Folder> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let (pid, n) = (std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let path = tmp_dir.join(format!("{}{pid}-{n}", Self::PREFIX));
        std::fs::create_dir(&path)?;
        Ok(Folder(path.canonicalize()?))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        remove(&self.0);
    }
}

/// Also what is in folders that the guest made read-only.
fn remove(folder: &Path) {
    let _ = std::fs::set_permissions(folder, Permissions::from_mode(0o700));
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|it| it.is_dir()) {
            remove(&entry.path());
        } else {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let _ = std::fs::remove_dir(folder);
}

/// Removes the folders of tracers that were killed.
pub fn sweep(tmp_dir: &Path) {
    let own = std::process::id().to_string();
    for entry in std::fs::read_dir(tmp_dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_str().and_then(|it| it.strip_prefix(Folder::PREFIX));
        let gone = |pid: &str| pid == own || !Path::new("/proc").join(pid).exists();
        if name.is_some_and(|it| it.split('-').next().is_some_and(gone)) {
            remove(&entry.path());
        }
    }
}

pub fn enter(ctx: &Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let first = t.ext.namespaces.first();
    match sc.nr {
        nr::CLONE | nr::UNSHARE => {
            let all = FLAGS.iter().fold(0, |all, flag| all | flag);
            let new = sc.args[0] as u32 & all;
            if new != 0 && new & NEWUSER == 0 && !is_root(t) {
                return Err(Errno::EPERM);
            }
            let rest = sc.args[0] & !u64::from(all);
            sc.set_arg(0, rest);
            if sc.nr == nr::UNSHARE {
                t.ext.namespaces.unshare(new);
                if new & (NEWUSER | NEWNS) != 0 || rest & libc::CLONE_FS as u64 != 0 {
                    t.fs = Rc::default();
                }
                if new & NEWNS != 0 {
                    ctx.unshare_mounts(t);
                }
                if rest == 0 {
                    sc.skip(0);
                }
            }
        }
        nr::SETNS => return Err(Errno::EPERM),
        nr::GETPID => sc.skip(t.ext.namespaces.pid(t.tgid).into()),
        // Not by the guest: its own filter would get to see the real number.
        nr::KILL | nr::TGKILL if first != 0 && sc.args[0] == 1 => {
            let [_, b, c, ..] = sc.args;
            // SAFETY: a signal for a tracee.
            let failed = unsafe { libc::syscall(sc.nr, first, b, c) } != 0;
            sc.skip(if failed { Errno::last().ret() } else { 0 });
        }
        // All others. The kernel would take every process of the user for that, with Android's app.
        nr::KILL if sc.args[0] as i32 == -1 => {
            let mut result = Errno::ESRCH.ret();
            let own = t.ext.namespaces.pids.as_ref();
            for other in
                members(ctx, own).filter(|it| ![t.tgid, first, ctx.first_pid].contains(&it.tgid))
            {
                // SAFETY: a signal for a tracee.
                if unsafe { libc::kill(other.tgid, sc.args[1] as i32) } == 0 {
                    result = 0;
                }
            }
            sc.skip(result);
        }
        _ if !t.ext.namespaces.root => {}
        nr::CAPSET => {
            if mem::read_pod::<u32>(t.pid, sc.args[1])? == 0 {
                t.ext.namespaces.drop_root();
            }
            sc.skip(0);
        }
        // The old root, below the new one after `pivot_root(".", ".")`.
        nr::UMOUNT2 if t.root.is_some() && path::guest_cwd(ctx, t).is_err() => {
            if mem::read_cstr(t.pid, sc.args[0], 1) == Ok(b".".to_vec()) {
                sc.skip(0);
            }
        }
        _ if t.ext.namespaces.offline => set_up_loopback(t, sc)?,
        _ => {}
    }
    Ok(())
}

/// The new network's loopback, which bubblewrap turns on: that is there already.
fn set_up_loopback(t: &Tracee, sc: &mut Syscall) -> Result<()> {
    const NETLINK_ROUTE: u64 = 0;
    const NLMSG_ERROR: u32 = 2;
    const SOCK_TYPE_MASK: u64 = 0xf;
    match sc.nr {
        nr::IOCTL if sc.args[1] as u32 == SIOCGIFINDEX => {
            if mem::read_cstr(t.pid, sc.args[2], 16)? == b"lo" {
                mem::write_pod(t.pid, sc.args[2] + 16, &1i32)?;
                sc.skip(0);
            }
        }
        // It talks to itself, and every request becomes the answer that it was done.
        nr::SOCKET if sc.args[0] == libc::AF_NETLINK as u64 && sc.args[2] == NETLINK_ROUTE => {
            sc.set_arg(0, libc::AF_UNIX as u64);
            sc.set_arg(1, sc.args[1] & !SOCK_TYPE_MASK | libc::SOCK_DGRAM as u64);
        }
        nr::BIND | nr::SENDTO => {
            let at = if sc.nr == nr::BIND { 1 } else { 4 };
            if sc.args[at] == 0
                || mem::read_pod::<u16>(t.pid, sc.args[at])? != libc::AF_NETLINK as u16
            {
                return Ok(());
            }
            let name = format!("\u{1}\0\0proot-route-{}-{}", t.tgid, sc.args[0]);
            let address = sc.push(t.pid, name.as_bytes())?;
            sc.set_arg(at, address);
            sc.set_arg(at + 1, name.len() as u64);
            if sc.nr == nr::SENDTO {
                let [_, _, sequence, port]: [u32; 4] = mem::read_pod(t.pid, sc.args[1])?;
                let done = [36, NLMSG_ERROR, sequence, port, 0, 0, 0, 0, 0];
                let done = sc.push(t.pid, &done.map(u32::to_ne_bytes).concat())?;
                sc.set_arg(1, done);
                sc.set_arg(2, 36);
            }
        }
        _ => {}
    }
    Ok(())
}

/// Refuses an address of `len` bytes that isn't on this device to those without a network.
pub fn check_address(t: &Tracee, addr: u64, len: usize) -> Result<()> {
    let mut to = [0u8; 28];
    let len = len.min(to.len());
    if !t.ext.namespaces.offline || addr == 0 || len < 2 {
        return Ok(());
    }
    mem::read(t.pid, addr, &mut to[..len])?;
    let is_local = match i32::from(to[0]) {
        // Sending takes the first for the second.
        libc::AF_UNSPEC | libc::AF_INET => matches!(to[4], 0 | 127),
        libc::AF_INET6 => {
            let ip: [u8; 16] = to[8..24].try_into().unwrap();
            let ip = Ipv6Addr::from(ip);
            let v4 = ip.to_ipv4_mapped();
            ip.is_loopback() || ip.is_unspecified() || v4.is_some_and(|it| it.is_loopback())
        }
        _ => true,
    };
    if is_local {
        Ok(())
    } else {
        Err(Errno(libc::ENETUNREACH))
    }
}

/// `host`, or another file for one of `/proc` that such a kernel doesn't have.
pub fn stand_in(host: Vec<u8>) -> Vec<u8> {
    const MAPS: [&[u8]; 3] = [b"/uid_map", b"/gid_map", b"/setgroups"];
    const NAMESPACES: [&[u8]; 6] = [b"/cgroup", b"/ipc", b"/net", b"/pid", b"/user", b"/uts"];
    if !host.starts_with(b"/proc/") {
        return host;
    }
    let slash = host.iter().rposition(|&it| it == b'/').unwrap_or(0);
    let (folder, name) = host.split_at(slash);
    if MAPS.contains(&name) {
        return b"/dev/null".to_vec();
    }
    let is_missing = || !Path::new(OsStr::from_bytes(&host)).exists();
    if folder.ends_with(b"/ns") && NAMESPACES.contains(&name) && is_missing() {
        return [folder, b"/mnt"].concat();
    }
    host
}

/// After path translation: mounts, and nobody writes to what is mounted read-only.
pub fn enter_post(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    if !t.ext.namespaces.root {
        return refuse_writes(ctx.cfg_of(t), t, sc);
    }
    let mut cfg = ctx.cfg_of(t).clone();
    match sc.nr {
        nr::MOUNT => mount(ctx, &mut cfg, t, sc)?,
        nr::MOUNT_SETATTR => {
            let guest = match sc.path(1) {
                Some(path) => place(&cfg, t, path)?.0,
                None => open_file(&cfg, t, sc.args[0] as i32)?.0,
            };
            let set = mem::read_pod::<u64>(t.pid, sc.args[3])?;
            if set & MS_RDONLY != 0 {
                make_read_only(&mut cfg, &guest, sc.args[2] & AT_RECURSIVE != 0)?;
            }
        }
        nr::UMOUNT2 => {
            let (guest, _) = place(&cfg, t, sc.path(0).ok_or(Errno::EINVAL)?)?;
            let later = cfg.binds.split_off(mount_at(&cfg, &guest)?).into_iter();
            let others = later.filter(|it| !it.guest.starts_with(&guest));
            cfg.binds.extend(others);
        }
        nr::PIVOT_ROOT => {
            pivot_root(&mut cfg, t, sc)?;
            t.ext.namespaces.forget_files();
        }
        // What is mounted stays when its file is deleted: it goes with its folder.
        nr::UNLINKAT if cfg.binds.iter().any(|it| is_file_of(it, sc.path(1))) => {}
        _ => {
            sc.need_exit |= matches!(sc.nr, nr::OPENAT | nr::OPENAT2);
            return refuse_writes(&cfg, t, sc);
        }
    }
    ctx.set_root(t, cfg, true);
    sc.skip(0);
    Ok(())
}

/// Whether `path` is the file of a `tmpfs` that `bind` shows.
fn is_file_of(bind: &Bind, path: Option<&PathArg>) -> bool {
    bind.folder.is_some() && path.is_some_and(|it| it.host == bind.host)
}

pub fn exit(ctx: &Ctx, t: &mut Tracee, sc: &mut Syscall) {
    let ret = t.regs.ret();
    if !t.ext.namespaces.root {
        return;
    }
    match sc.nr {
        // A device that Android hides. bubblewrap can do without those that don't exist.
        nr::FSTAT if ret == Errno::EACCES.ret() => sc.result = Some(Errno::ENOENT.ret()),
        _ if ret < 0 => {}
        nr::OPENAT | nr::OPENAT2 => {
            // One relative to a folder from before a `chroot` may not be in its root.
            let is_visible = |it: &&PathArg| path::to_guest(ctx.cfg_of(t), &it.host).is_some();
            if let Some(path) = sc.path(1).filter(is_visible) {
                let paths = (tidy(&path.guest), tidy(&path.host));
                t.ext.namespaces.files.insert(ret as i32, paths);
            }
        }
        nr::EXECVE | nr::EXECVEAT if !t.ext.fake_id0.cred.is_root() => t.ext.namespaces.drop_root(),
        _ => {}
    }
}

/// The first thread of each process in `pids`, or of all.
fn members<'a>(ctx: &'a Ctx, pids: Option<&'a Rc<Pids>>) -> impl Iterator<Item = &'a Tracee> {
    ctx.tracees.values().filter(move |it| {
        let own = it.ext.namespaces.pids.as_ref();
        let mut all = std::iter::successors(own, |it| it.outer.as_ref());
        it.pid == it.tgid && pids.is_none_or(|pids| all.any(|it| Rc::ptr_eq(it, pids)))
    })
}

/// With the first process of a namespace, all others in it end.
pub fn on_exit(ctx: &Ctx, t: &Tracee) {
    let own = t.ext.namespaces.pids.as_ref();
    let ended = own.filter(|it| it.first.get() == t.pid);
    for other in ended.into_iter().flat_map(|it| members(ctx, Some(it))) {
        // SAFETY: plain kill(2) on a tracee.
        unsafe { libc::kill(other.pid, libc::SIGKILL) };
    }
}

fn mount(ctx: &Ctx, cfg: &mut Config, t: &Tracee, sc: &Syscall) -> Result<()> {
    let flags = sc.args[3];
    let (guest, _) = place(cfg, t, sc.path(1).ok_or(Errno::EINVAL)?)?;
    if flags & MS_REMOUNT != 0 {
        if flags & MS_RDONLY != 0 {
            return make_read_only(cfg, &guest, false);
        }
        // Who mounted it read-only wants it to stay so.
        let at = mount_at(cfg, &guest)?;
        return if cfg.binds[at].read_only {
            Err(Errno::EPERM)
        } else {
            Ok(())
        };
    }
    if flags & MS_BIND != 0 {
        let (from, host) = place(cfg, t, sc.path(0).ok_or(Errno::EINVAL)?)?;
        let new = shown(cfg, &from, &host, flags & MS_REC != 0, &guest);
        cfg.binds.extend(new);
        return Ok(());
    }
    if flags & MS_PROPAGATION != 0 {
        return Ok(());
    }
    let system = |from: &str| {
        let from = Path::new(from);
        shown(&ctx.cfg, from, &path::to_host(&ctx.cfg, from), true, &guest)
    };
    let new = match &mem::read_cstr(t.pid, sc.args[2], 64)?[..] {
        b"proc" => system("/proc"),
        b"sysfs" => system("/sys"),
        b"devpts" => {
            let mut new = system("/dev/pts");
            new.push(Bind {
                host: path::to_host(&ctx.cfg, Path::new("/dev/ptmx")),
                guest: guest.join("ptmx"),
                ..Default::default()
            });
            new
        }
        b"tmpfs" => {
            let folder = Folder::new(&ctx.cfg.tmp_dir)?;
            vec![Bind {
                host: folder.0.clone(),
                guest,
                folder: Some(Rc::new(folder)),
                ..Default::default()
            }]
        }
        _ => return Err(Errno(libc::ENODEV)),
    };
    cfg.binds.extend(new);
    Ok(())
}

/// What a mount of `from`, whose host path is `host`, at `guest` shows, with `all` also what is
/// mounted below `from` in `cfg`.
pub fn shown(cfg: &Config, from: &Path, host: &Path, all: bool, guest: &Path) -> Vec<Bind> {
    let on = path::bind_index(cfg, from);
    let top = Bind {
        host: tidy(host),
        guest: guest.into(),
        ..on.map(|i| cfg.binds[i].clone()).unwrap_or_default()
    };
    let above = &cfg.binds[on.map_or(0, |i| i + 1)..];
    let below = above.iter().filter_map(|it| {
        Some(Bind {
            guest: tidy(&guest.join(it.guest.strip_prefix(from).ok()?)),
            ..it.clone()
        })
    });
    [top].into_iter().chain(below.filter(|_| all)).collect()
}

fn pivot_root(cfg: &mut Config, t: &Tracee, sc: &Syscall) -> Result<()> {
    let (new, _) = place(cfg, t, sc.path(0).ok_or(Errno::EINVAL)?)?;
    let (old, _) = place(cfg, t, sc.path(1).ok_or(Errno::EINVAL)?)?;
    let at = mount_at(cfg, &new)?;
    let old = Path::new("/").join(old.strip_prefix(&new).map_err(|_| Errno::EINVAL)?);
    let host = cfg.binds[at].host.clone();
    let mut outside = vec![Bind {
        host: std::mem::replace(&mut cfg.rootfs, host),
        guest: "/".into(),
        ..Default::default()
    }];
    let mut inside = Vec::new();
    for (i, mut it) in std::mem::take(&mut cfg.binds).into_iter().enumerate() {
        match it.guest.strip_prefix(&new) {
            Ok(rest) if i >= at => {
                it.guest = tidy(&Path::new("/").join(rest));
                inside.push(it);
            }
            _ => {
                // It hides what was there.
                if it.guest == Path::new("/") {
                    outside.clear();
                }
                outside.push(it);
            }
        }
    }
    // On top of the new root, it is only there to be unmounted.
    if old != Path::new("/") {
        for it in &mut outside {
            it.guest = tidy(&old.join(it.guest.strip_prefix("/").unwrap_or(&it.guest)));
        }
        inside.append(&mut outside);
    }
    cfg.binds = inside;
    Ok(())
}

/// Index of the mount at `guest`.
fn mount_at(cfg: &Config, guest: &Path) -> Result<usize> {
    let at = cfg.binds.iter().rposition(|it| it.guest == guest);
    at.ok_or(Errno::EINVAL)
}

/// The mount at `guest`, with `all` those below it too.
fn make_read_only(cfg: &mut Config, guest: &Path, all: bool) -> Result<()> {
    let at = mount_at(cfg, guest)?;
    for it in &mut cfg.binds[at..] {
        it.read_only |= it.guest == guest || all && it.guest.starts_with(guest);
    }
    Ok(())
}

/// `EROFS` for what changes a read-only mount, or asks whether it could.
fn refuse_writes(cfg: &Config, t: &Tracee, sc: &Syscall) -> Result<()> {
    if t.root.is_none() {
        return Ok(());
    }
    let open = |flags: u64| {
        let is = |bits: i32| flags & bits as u64 != 0 && flags & libc::O_PATH as u64 == 0;
        // That fails with `EEXIST`, which tells bubblewrap that it can mount something there.
        let only_new = is(libc::O_CREAT) && is(libc::O_EXCL);
        (
            is(libc::O_ACCMODE | libc::O_TRUNC) && !only_new,
            is(libc::O_CREAT),
        )
    };
    // Whether it writes to a file that exists, and to one that doesn't.
    let (old, new) = match sc.nr {
        nr::OPENAT => open(sc.args[2]),
        nr::OPENAT2 => open(mem::read_pod(t.pid, sc.args[2])?),
        nr::FACCESSAT | nr::FACCESSAT2 => (sc.args[2] & libc::W_OK as u64 != 0, false),
        nr::MKNODAT | nr::MKDIRAT | nr::SYMLINKAT | nr::LINKAT | nr::BIND => (false, true),
        nr::UNLINKAT
        | nr::RENAMEAT
        | nr::RENAMEAT2
        | nr::TRUNCATE
        | nr::FCHMOD
        | nr::FCHMODAT
        | nr::FCHMODAT2
        | nr::FCHOWN
        | nr::FCHOWNAT
        | nr::UTIMENSAT
        | nr::SETXATTR
        | nr::LSETXATTR
        | nr::FSETXATTR
        | nr::REMOVEXATTR
        | nr::LREMOVEXATTR => (true, true),
        _ => return Ok(()),
    };
    // Devices, pipes and sockets can be written to all the same.
    let opens = matches!(
        sc.nr,
        nr::OPENAT | nr::OPENAT2 | nr::FACCESSAT | nr::FACCESSAT2
    );
    let refuse = |(guest, host): (PathBuf, PathBuf)| {
        let on = path::bind_index(cfg, &guest);
        on.is_some_and(|i| cfg.binds[i].read_only)
            && match std::fs::symlink_metadata(host) {
                Ok(about) => old && (!opens || about.is_file() || about.is_dir()),
                Err(_) => new,
            }
    };
    let refused = if sc.paths.is_empty() {
        open_file(cfg, t, sc.args[0] as i32).is_ok_and(refuse)
    } else {
        let mut places = sc.paths.iter().filter_map(|it| place(cfg, t, it).ok());
        places.any(refuse)
    };
    if refused {
        Err(Errno(libc::EROFS))
    } else {
        Ok(())
    }
}

/// The guest and host path of an argument, also when it is a link to a file that is open.
fn place(cfg: &Config, t: &Tracee, path: &PathArg) -> Result<(PathBuf, PathBuf)> {
    let fd = path.host.strip_prefix(format!("/proc/{}/fd", t.tgid)).ok();
    match fd.and_then(|fd| fd.to_str()?.parse().ok()) {
        Some(fd) => open_file(cfg, t, fd),
        None => Ok((tidy(&path.guest), tidy(&path.host))),
    }
}

fn open_file(cfg: &Config, t: &Tracee, fd: i32) -> Result<(PathBuf, PathBuf)> {
    if let Some(paths) = opened(t, fd) {
        return Ok(paths.clone());
    }
    let host = fd_host_path(t, fd).ok_or(Errno::EBADF)?;
    Ok((path::to_guest(cfg, &host).ok_or(Errno::EINVAL)?, host))
}

/// Without a `/` or `/.` at its end.
fn tidy(path: &Path) -> PathBuf {
    path.components().collect()
}
