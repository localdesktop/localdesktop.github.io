//! Shared memory. A segment is a memfd (or, where `memfd_create` is refused, an unlinked file
//! in the tracer's temporary directory) held open by the tracer; the guest maps it after
//! opening it through `/proc/<tracer>/fd/N`.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use super::{
    command, for_each_process, now, page_size, Answer, IpcObject, ObjRef, Perm, Stage, IPC_INFO,
    IPC_RMID, IPC_SET, IPC_STAT, MAX_IDS, PERM_SIZE,
};
use crate::arch::nr;
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

const SHM_RDONLY: u64 = 0o10000;
const SHM_RND: u64 = 0o20000;
const SHM_EXEC: u64 = 0o100000;
const SHM_LOCK: i32 = 11;
const SHM_UNLOCK: i32 = 12;
const SHM_STAT: i32 = 13;
const SHM_INFO: i32 = 14;
const SHM_STAT_ANY: i32 = 15;
/// Mode bits Linux shows for a removed segment that is still attached, and a locked one.
const SHM_DEST: u32 = 0o1000;
const SHM_LOCKED: u32 = 0o2000;
const SHMMAX: u64 = u64::MAX - (1 << 24);
const MFD_CLOEXEC: u32 = 1;

pub struct Segment {
    perm: Perm,
    size: u64,
    fd: OwnedFd,
    atime: i64,
    dtime: i64,
    ctime: i64,
    cpid: i32,
    lpid: i32,
    /// `IPC_RMID` came while attached: freed when the last attachment goes.
    removed: bool,
}

impl IpcObject for Segment {
    fn perm(&self) -> &Perm {
        &self.perm
    }
}

/// A segment mapped in a process.
#[derive(Clone, Debug)]
pub struct Attach {
    obj: ObjRef,
    addr: u64,
    size: u64,
}

/// A `shmat` in progress. `args` tells it apart from a new `shmat` (a signal handler's).
#[derive(Clone, Debug)]
pub struct Chain {
    args: [u64; 6],
    obj: ObjRef,
    addr: u64,
    size: u64,
    step: Step,
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Open,
    Map { fd: i64 },
    Close { fd: i64, result: i64 },
}

pub fn get(ctx: &mut Ctx, t: &Tracee, sc: &mut Syscall) -> Answer {
    let key = sc.args[0] as i32;
    let size = sc.args[1];
    let flags = sc.args[2] as i32;
    let g = &mut ctx.ext.sysvipc;
    if let Some(r) = g.shm.find_key(key, flags)? {
        if size > g.shm.get(r).map_or(0, |s| s.size) {
            return Err(Errno::EINVAL);
        }
        return Ok(Some(r.id()));
    }
    if size == 0 || size > SHMMAX {
        return Err(Errno::EINVAL);
    }
    let memfd = *g.memfd.get_or_insert_with(memfd_works);
    let fd = backing(memfd, &ctx.cfg.tmp_dir, size)?;
    let segment = Segment {
        perm: Perm::new(key, flags, t),
        size,
        fd,
        atime: 0,
        dtime: 0,
        ctime: now(),
        cpid: t.tgid,
        lpid: 0,
        removed: false,
    };
    Ok(Some(g.shm.insert(segment)?.id()))
}

pub fn attach(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Answer {
    let chain = match t.ext.sysvipc.shmat.take() {
        Some(c) if c.args == sc.args => c,
        _ => start_attach(ctx, sc)?,
    };
    match chain.step {
        Step::Open => {
            let fd = ctx
                .ext
                .sysvipc
                .shm
                .get(chain.obj)
                .ok_or(Errno::EINVAL)?
                .fd
                .as_raw_fd();
            sc.ext.sysvipc.open_fd = Some(fd);
        }
        Step::Map { fd } => {
            let mut prot = libc::PROT_READ;
            if sc.args[2] & SHM_RDONLY == 0 {
                prot |= libc::PROT_WRITE;
            }
            if sc.args[2] & SHM_EXEC != 0 {
                prot |= libc::PROT_EXEC;
            }
            let mut flags = libc::MAP_SHARED;
            if chain.addr != 0 {
                flags |= libc::MAP_FIXED;
            }
            replace(
                sc,
                nr::MMAP,
                [
                    chain.addr,
                    chain.size,
                    prot as u64,
                    flags as u64,
                    fd as u64,
                    0,
                ],
            );
        }
        Step::Close { fd, .. } => replace(sc, nr::CLOSE, [fd as u64, 0, 0, 0, 0, 0]),
    }
    sc.ext.sysvipc.stage = Stage::Shmat;
    t.ext.sysvipc.shmat = Some(chain);
    Ok(None)
}

fn start_attach(ctx: &Ctx, sc: &Syscall) -> Result<Chain> {
    let obj = ctx.ext.sysvipc.shm.lookup(sc.args[0])?;
    let page = page_size();
    let mut addr = sc.args[1];
    if !addr.is_multiple_of(page) {
        if sc.args[2] & SHM_RND == 0 {
            return Err(Errno::EINVAL);
        }
        addr &= !(page - 1);
    }
    let size = ctx
        .ext
        .sysvipc
        .shm
        .get(obj)
        .map_or(0, |s| s.size)
        .div_ceil(page)
        * page;
    Ok(Chain {
        args: sc.args,
        obj,
        addr,
        size,
        step: Step::Open,
    })
}

/// Exit of one `shmat` step: either rewinds the guest to the next step or gives the result.
pub fn attach_step_done(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) {
    let Some(mut chain) = t.ext.sysvipc.shmat.take() else {
        return;
    };
    let ret = t.regs.ret();
    chain.step = match chain.step {
        Step::Open if ret < 0 => {
            sc.result = Some(ret);
            return;
        }
        Step::Open => Step::Map { fd: ret },
        Step::Map { fd } => {
            if ret >= 0 {
                let attach = Attach {
                    obj: chain.obj,
                    addr: ret as u64,
                    size: chain.size,
                };
                t.ext.sysvipc.process.borrow_mut().maps.push(attach);
                if let Some(s) = ctx.ext.sysvipc.shm.get_mut(chain.obj) {
                    s.atime = now();
                    s.lpid = t.tgid;
                }
            }
            Step::Close { fd, result: ret }
        }
        Step::Close { result, .. } => {
            sc.result = Some(result);
            return;
        }
    };
    t.ext.sysvipc.shmat = Some(chain);
    super::restart(t, sc);
}

/// The `openat` step, after path translation: it names a host path the guest can't name.
pub fn open_backing(t: &Tracee, sc: &mut Syscall, fd: i32) -> Result<()> {
    let path = format!("/proc/{}/fd/{fd}", std::process::id());
    let access = if sc.args[2] & SHM_RDONLY != 0 {
        libc::O_RDONLY
    } else {
        libc::O_RDWR
    };
    let path = sc.push_cstr(t.pid, path.as_bytes())?;
    replace(
        sc,
        nr::OPENAT,
        [
            libc::AT_FDCWD as u64,
            path,
            (access | libc::O_CLOEXEC) as u64,
            0,
            0,
            0,
        ],
    );
    Ok(())
}

pub fn detach(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Answer {
    let addr = sc.args[0];
    let attach = {
        let mut p = t.ext.sysvipc.process.borrow_mut();
        let i = p
            .maps
            .iter()
            .position(|m| m.addr == addr)
            .ok_or(Errno::EINVAL)?;
        p.maps.remove(i)
    };
    if let Some(s) = ctx.ext.sysvipc.shm.get_mut(attach.obj) {
        s.dtime = now();
        s.lpid = t.tgid;
    }
    reap(ctx, t);
    replace(sc, nr::MUNMAP, [addr, attach.size, 0, 0, 0, 0]);
    sc.ext.sysvipc.stage = Stage::Replaced;
    Ok(None)
}

pub fn control(ctx: &mut Ctx, t: &Tracee, sc: &mut Syscall) -> Answer {
    let cmd = command(sc.args[1]);
    let buf = sc.args[2];
    match cmd {
        IPC_INFO => {
            let mut out = [0u8; 72];
            let page = page_size();
            for (i, v) in [SHMMAX, 1, MAX_IDS as u64, MAX_IDS as u64, SHMMAX / page]
                .into_iter()
                .enumerate()
            {
                super::put(&mut out, i * 8, v.to_le_bytes());
            }
            mem::write(t.pid, buf, &out)?;
            return Ok(Some(ctx.ext.sysvipc.shm.max_index()));
        }
        SHM_INFO => {
            let shm = &ctx.ext.sysvipc.shm;
            let page = page_size();
            let pages: u64 = shm.iter().map(|(_, s)| s.size.div_ceil(page)).sum();
            let mut out = [0u8; 48];
            super::put(&mut out, 0, (shm.iter().count() as i32).to_le_bytes());
            super::put(&mut out, 8, pages.to_le_bytes());
            super::put(&mut out, 16, pages.to_le_bytes());
            mem::write(t.pid, buf, &out)?;
            return Ok(Some(shm.max_index()));
        }
        SHM_STAT | SHM_STAT_ANY => {
            let (r, s) = ctx.ext.sysvipc.shm.at_index(sc.args[0])?;
            mem::write(t.pid, buf, &encode(r, s, attach_count(ctx, t, r)))?;
            return Ok(Some(r.id()));
        }
        _ => {}
    }
    let r = ctx.ext.sysvipc.shm.lookup(sc.args[0])?;
    match cmd {
        IPC_STAT => {
            let s = ctx.ext.sysvipc.shm.get(r).ok_or(Errno::EINVAL)?;
            mem::write(t.pid, buf, &encode(r, s, attach_count(ctx, t, r)))?;
        }
        IPC_SET => {
            let s = ctx.ext.sysvipc.shm.get_mut(r).ok_or(Errno::EINVAL)?;
            s.perm.set_from(t.pid, buf)?;
            s.ctime = now();
        }
        IPC_RMID => {
            let s = ctx.ext.sysvipc.shm.get_mut(r).ok_or(Errno::EINVAL)?;
            s.removed = true;
            s.perm.key = super::IPC_PRIVATE;
            s.perm.mode |= SHM_DEST;
            reap(ctx, t);
        }
        SHM_LOCK | SHM_UNLOCK => {
            let s = ctx.ext.sysvipc.shm.get_mut(r).ok_or(Errno::EINVAL)?;
            if cmd == SHM_LOCK {
                s.perm.mode |= SHM_LOCKED;
            } else {
                s.perm.mode &= !SHM_LOCKED;
            }
        }
        _ => return Err(Errno::EINVAL),
    }
    Ok(Some(0))
}

/// Frees removed segments nobody has attached any more.
pub fn reap(ctx: &mut Ctx, t: &Tracee) {
    if !ctx.ext.sysvipc.shm.iter().any(|(_, s)| s.removed) {
        return;
    }
    let counts = attach_counts(ctx, t);
    let dead: Vec<ObjRef> = ctx
        .ext
        .sysvipc
        .shm
        .iter()
        .filter(|(r, s)| s.removed && !counts.contains_key(r))
        .map(|(r, _)| r)
        .collect();
    for r in dead {
        ctx.ext.sysvipc.shm.remove(r);
    }
}

fn attach_counts(ctx: &Ctx, t: &Tracee) -> HashMap<ObjRef, u64> {
    let mut counts = HashMap::new();
    for_each_process(ctx, t, |p| {
        for m in &p.maps {
            *counts.entry(m.obj).or_insert(0) += 1;
        }
    });
    counts
}

fn attach_count(ctx: &Ctx, t: &Tracee, r: ObjRef) -> u64 {
    let mut n = 0;
    for_each_process(ctx, t, |p| {
        n += p.maps.iter().filter(|m| m.obj == r).count() as u64
    });
    n
}

/// `struct shmid64_ds`.
fn encode(r: ObjRef, s: &Segment, nattch: u64) -> [u8; 112] {
    let mut out = [0u8; 112];
    s.perm.encode(&mut out, r.generation);
    super::put(&mut out, PERM_SIZE, s.size.to_le_bytes());
    super::put(&mut out, 56, s.atime.to_le_bytes());
    super::put(&mut out, 64, s.dtime.to_le_bytes());
    super::put(&mut out, 72, s.ctime.to_le_bytes());
    super::put(&mut out, 80, s.cpid.to_le_bytes());
    super::put(&mut out, 84, s.lpid.to_le_bytes());
    super::put(&mut out, 88, nattch.to_le_bytes());
    out
}

fn replace(sc: &mut Syscall, nr: i64, args: [u64; 6]) {
    sc.new_nr = nr;
    sc.new_args = args;
    sc.need_exit = true;
}

fn backing(memfd: bool, tmp_dir: &Path, size: u64) -> Result<OwnedFd> {
    let fd = if memfd {
        let fd = unsafe { libc::syscall(nr::MEMFD_CREATE, c"sysvipc-shm".as_ptr(), MFD_CLOEXEC) };
        if fd < 0 {
            return Err(Errno(libc::ENOSPC));
        }
        unsafe { OwnedFd::from_raw_fd(fd as i32) }
    } else {
        unlinked_file(tmp_dir)?
    };
    if !fd_headroom(fd.as_raw_fd())
        || unsafe { libc::ftruncate(fd.as_raw_fd(), size as libc::off_t) } < 0
    {
        return Err(Errno(libc::ENOSPC));
    }
    Ok(fd)
}

/// Whether the tracer still has descriptors to spare once it holds `fd` (they are allocated
/// lowest first): the last quarter of the limit, up to 256, stays free for its own work.
fn fd_headroom(fd: i32) -> bool {
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } != 0 {
        return true;
    }
    let limit = lim.rlim_cur.min(i32::MAX as libc::rlim_t) as i64;
    (fd as i64) < limit - (limit / 4).min(256)
}

/// A new file in `dir`, already unlinked: it lives as long as the tracer keeps it open.
fn unlinked_file(dir: &Path) -> Result<OwnedFd> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    for _ in 0..64 {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!(".ldproot-shm-{}-{n}", std::process::id()));
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(f) => {
                let _ = std::fs::remove_file(&path);
                return Ok(f.into());
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => break,
        }
    }
    Err(Errno(libc::ENOSPC))
}

/// Android 8 and 9 kill apps that call `memfd_create` with SIGSYS, and SELinux may refuse to
/// reopen an app's memfd through `/proc` (no `open` on `appdomain_tmpfs`), which is how the guest
/// maps it, so both are tried in a child.
fn memfd_works() -> bool {
    match unsafe { libc::fork() } {
        0 => unsafe {
            libc::signal(libc::SIGSYS, libc::SIG_DFL);
            let fd = libc::syscall(nr::MEMFD_CREATE, c"probe".as_ptr(), MFD_CLOEXEC);
            let mut path = [0u8; 32];
            let reopened = fd >= 0 && {
                let mut w = &mut path[..];
                let _ = std::io::Write::write_fmt(&mut w, format_args!("/proc/self/fd/{fd}\0"));
                libc::open(path.as_ptr().cast(), libc::O_RDWR | libc::O_CLOEXEC) >= 0
            };
            libc::_exit(if reopened { 0 } else { 1 });
        },
        -1 => false,
        pid => {
            let mut status = 0;
            while unsafe { libc::waitpid(pid, &mut status, 0) } < 0 {
                if std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                    return false;
                }
            }
            libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0
        }
    }
}

/// `/proc/sysvipc/shm`, in the kernel's format.
pub fn proc_table(ctx: &Ctx, t: &Tracee, out: &mut String) {
    use std::fmt::Write;
    out.push_str("       key      shmid perms                  size  cpid  lpid nattch   uid   gid  cuid  cgid      atime      dtime      ctime                   rss                  swap\n");
    let page = page_size();
    for (r, s) in ctx.ext.sysvipc.shm.iter() {
        let p = &s.perm;
        let rss = s.size.div_ceil(page) * page;
        let _ = writeln!(
            out,
            "{:10} {:10}  {:4o} {:21} {:5} {:5}  {:5} {:5} {:5} {:5} {:5} {:10} {:10} {:10} {:21} {:21}",
            p.key, r.id(), p.mode, s.size, s.cpid, s.lpid, attach_count(ctx, t, r), p.uid, p.gid, p.cuid, p.cgid,
            s.atime, s.dtime, s.ctime, rss, 0
        );
    }
}
