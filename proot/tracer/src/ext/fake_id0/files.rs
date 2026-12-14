//! Path syscalls that create, remove, rename or change the owner or mode of files, and the
//! permission checks the real kernel can't make because every file belongs to the real user.

use std::path::Path;

use super::{host_chmod, host_lstat, in_rootfs, is_type, target, Meta, MetaPath, PerSyscall};
use crate::arch::nr;
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::ext::fake_id0::ids::Cred;
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

const UNSET: u32 = u32::MAX;
const RENAME_EXCHANGE: u64 = 2;
const AT_EACCESS: u64 = 0x200;
const UTIME_NOW: i64 = (1 << 30) - 1;
const UTIME_OMIT: i64 = (1 << 30) - 2;

/// A file being created: the meta file it gets once the syscall succeeded.
#[derive(Clone, Debug)]
pub struct Create(Meta);

/// Owner bits the real user needs to keep using a file (and a directory).
fn owner_bits(is_dir: bool) -> u32 {
    if is_dir {
        0o700
    } else {
        0o600
    }
}

/// `openat`, `openat2`, `mkdirat`, `mknodat`.
pub fn enter_create(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let Some(host) = sc.path(1).map(|p| p.host.clone()) else {
        return Ok(());
    };
    if !in_rootfs(ctx, &host) {
        if sc.nr == nr::MKNODAT {
            sc.ext.fake_id0 = PerSyscall::PermErr { always: false };
            sc.need_exit = true;
        }
        return Ok(());
    }
    let (flags, how) = match sc.nr {
        nr::OPENAT => (sc.args[2], None),
        nr::OPENAT2 => match read_open_how(t.pid, sc.args[2], sc.args[3]) {
            Some(how) => (u64::from_ne_bytes(how[..8].try_into().unwrap()), Some(how)),
            None => return Ok(()),
        },
        _ => (libc::O_CREAT as u64, None),
    };
    let creating = flags & libc::O_CREAT as u64 != 0;
    let existing = if creating { host_lstat(&host) } else { None };
    let cred = &t.ext.fake_id0.cred;
    if !creating || existing.is_some() {
        if !cred.is_root() && (sc.nr == nr::OPENAT || sc.nr == nr::OPENAT2) {
            check_open(ctx, cred, &host, flags)?;
        }
        return Ok(());
    }
    if !cred.is_root() {
        check_dirs(ctx, cred, &host, 2)?;
    }

    let mode_index = if sc.nr == nr::OPENAT { 3 } else { 2 };
    let asked = match &how {
        Some(h) => u64::from_ne_bytes(h[8..16].try_into().unwrap()) as u32,
        None => sc.args[mode_index] as u32,
    };
    let mut kind = if sc.nr == nr::MKNODAT {
        asked & libc::S_IFMT
    } else {
        0
    };
    let is_dir = sc.nr == nr::MKDIRAT;
    let umask = t.ext.fake_id0.umask;
    // The real file keeps the set-id and sticky bits (stat shows them from there) and what the
    // real user needs to use it.
    let real_arg = (asked & !umask & 0o7777) | owner_bits(is_dir);
    if sc.nr == nr::MKNODAT && (is_type(kind, libc::S_IFCHR) || is_type(kind, libc::S_IFBLK)) {
        if !cred.is_root() {
            return Ok(());
        }
        // Device nodes need CAP_MKNOD: an empty regular file stands in for it.
        kind = libc::S_IFREG;
        sc.set_arg(3, 0);
    }
    let meta = Meta {
        mode: asked & !umask & 0o777,
        uid: cred.uid.fs,
        gid: cred.gid.fs,
    };
    match how {
        Some(mut h) => {
            h[8..16].copy_from_slice(&(real_arg as u64).to_ne_bytes());
            let addr = sc.push(t.pid, &h)?;
            sc.set_arg(2, addr);
        }
        None => sc.set_arg(mode_index, (kind | real_arg) as u64),
    }
    sc.ext.fake_id0 = PerSyscall::Create(Create(meta));
    sc.need_exit = true;
    Ok(())
}

/// Every file the guest creates gets a meta file, as with PRoot: files without one show as
/// owned by whoever looks.
pub fn exit_create(sc: &Syscall, c: &Create, ret: i64) {
    let ok = if sc.nr == nr::OPENAT || sc.nr == nr::OPENAT2 {
        ret >= 0
    } else {
        ret == 0
    };
    if !ok {
        return;
    }
    if let Some(m) = sc.path(1).and_then(|p| MetaPath::of(&p.host)) {
        let _ = m.write(&c.0);
    }
}

/// Opening an existing file the guest gave an owner and mode: the real kernel lets the real
/// user in, so check the fake ones.
fn check_open(ctx: &Ctx, cred: &Cred, host: &Path, flags: u64) -> Result<()> {
    let Some(meta) = MetaPath::of(host).and_then(|m| m.read()) else {
        return Ok(());
    };
    check_dirs(ctx, cred, host, 0)?;
    let want = match flags as i32 & libc::O_ACCMODE {
        libc::O_WRONLY => 2,
        libc::O_RDWR => 6,
        _ => 4,
    };
    if !cred.permits(true, &meta, false, want) {
        return Err(Errno::EACCES);
    }
    Ok(())
}

/// Search permission on every directory above `host` inside the rootfs, plus `want` on its
/// parent, as far as meta files say. Only called for non-root callers.
fn check_dirs(ctx: &Ctx, cred: &Cred, host: &Path, want: u32) -> Result<()> {
    let mut want = want | 1;
    let mut dir = host.parent();
    while let Some(d) = dir.filter(|d| d.starts_with(&ctx.cfg.rootfs)) {
        if let Some(meta) = MetaPath::of(d).and_then(|m| m.read()) {
            if !cred.permits(true, &meta, true, want) {
                return Err(Errno::EACCES);
            }
        }
        want = 1;
        dir = d.parent();
    }
    Ok(())
}

/// `unlinkat`: the meta file goes with the file. `rmdir` first removes the meta files left in
/// a directory that holds nothing else, since the guest can't see them to remove them.
pub fn enter_unlink(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let Some(host) = sc.path(1).map(|p| p.host.clone()) else {
        return Ok(());
    };
    if !in_rootfs(ctx, &host) {
        return Ok(());
    }
    let cred = &t.ext.fake_id0.cred;
    if !cred.is_root() {
        check_dirs(ctx, cred, &host, 2)?;
    }
    if sc.args[2] & libc::AT_REMOVEDIR as u64 != 0 {
        remove_orphan_meta_files(&host);
    }
    sc.ext.fake_id0 = PerSyscall::Unlink;
    sc.need_exit = true;
    Ok(())
}

pub fn exit_unlink(sc: &Syscall, ret: i64) {
    if ret != 0 {
        return;
    }
    if let Some(m) = sc.path(1).and_then(|p| MetaPath::of(&p.host)) {
        m.remove();
    }
}

fn remove_orphan_meta_files(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut metas = Vec::new();
    for e in entries.flatten() {
        let name = e.file_name();
        if !std::os::unix::ffi::OsStrExt::as_bytes(name.as_os_str()).starts_with(super::meta::TAG) {
            return;
        }
        metas.push(e.path());
    }
    for m in metas {
        let _ = std::fs::remove_file(m);
    }
}

/// `renameat`, `renameat2`: the meta file follows the file.
pub fn enter_rename(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let (Some(old), Some(new)) = (sc.path(1), sc.path(3)) else {
        return Ok(());
    };
    if !in_rootfs(ctx, &old.host) && !in_rootfs(ctx, &new.host) {
        return Ok(());
    }
    let cred = &t.ext.fake_id0.cred;
    if !cred.is_root() {
        check_dirs(ctx, cred, &old.host, 2)?;
        check_dirs(ctx, cred, &new.host, 2)?;
    }
    let exchange = sc.nr == nr::RENAMEAT2 && sc.args[4] & RENAME_EXCHANGE != 0;
    sc.ext.fake_id0 = PerSyscall::Rename { exchange };
    sc.need_exit = true;
    Ok(())
}

pub fn exit_rename(ctx: &Ctx, sc: &Syscall, ret: i64, exchange: bool) {
    let (Some(old), Some(new)) = (sc.path(1), sc.path(3)) else {
        return;
    };
    if ret != 0 || old.host == new.host {
        return;
    }
    let meta = |p: &Path| {
        if in_rootfs(ctx, p) {
            MetaPath::of(p)
        } else {
            None
        }
    };
    match (meta(&old.host), meta(&new.host)) {
        (Some(from), Some(to)) if exchange => exchange_metas(&from, &to),
        (Some(from), Some(to)) => {
            if !from.rename_to(&to) {
                to.remove();
            }
        }
        (Some(only), None) | (None, Some(only)) => {
            only.remove();
        }
        (None, None) => {}
    }
}

fn exchange_metas(a: &MetaPath, b: &MetaPath) {
    let r = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            a.as_cstr().as_ptr(),
            libc::AT_FDCWD,
            b.as_cstr().as_ptr(),
            RENAME_EXCHANGE as libc::c_uint,
        )
    };
    if r == 0 {
        return;
    }
    // At most one of them exists (or the kernel has no RENAME_EXCHANGE): move it across.
    if !a.rename_to(b) {
        b.rename_to(a);
    }
}

/// `linkat` (when link2symlink left it a real hard link): the new name shares the inode, so it
/// gets the same meta file.
pub fn enter_link(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let (Some(old), Some(new)) = (sc.path(1), sc.path(3)) else {
        return Ok(());
    };
    if !in_rootfs(ctx, &new.host) {
        return Ok(());
    }
    let cred = &t.ext.fake_id0.cred;
    if !cred.is_root() {
        check_dirs(ctx, cred, &old.host, 0)?;
        check_dirs(ctx, cred, &new.host, 2)?;
    }
    sc.ext.fake_id0 = PerSyscall::Link;
    sc.need_exit = true;
    Ok(())
}

pub fn exit_link(ctx: &Ctx, sc: &Syscall, ret: i64) {
    let (Some(old), Some(new)) = (sc.path(1), sc.path(3)) else {
        return;
    };
    if ret != 0 || sc.new_nr != nr::LINKAT {
        return;
    }
    let Some(to) = MetaPath::of(&new.host) else {
        return;
    };
    let from = if in_rootfs(ctx, &old.host) {
        MetaPath::of(&old.host).and_then(|m| m.read())
    } else {
        None
    };
    match from {
        Some(meta) => {
            let _ = to.write(&meta);
        }
        None => {
            to.remove();
        }
    }
}

/// `symlinkat`: the permission check on the directory it goes in.
pub fn enter_symlink(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let cred = &t.ext.fake_id0.cred;
    match sc.path(2) {
        Some(p) if !cred.is_root() && in_rootfs(ctx, &p.host) => check_dirs(ctx, cred, &p.host, 2)?,
        _ => {}
    }
    fresh(ctx, sc, 2);
    Ok(())
}

/// Asks the exit stop to drop the stale meta file of the object created at path argument `index`.
pub fn fresh(ctx: &Ctx, sc: &mut Syscall, index: usize) {
    if sc.path(index).is_some_and(|p| in_rootfs(ctx, &p.host)) {
        sc.ext.fake_id0 = PerSyscall::Fresh(index);
        sc.need_exit = true;
    }
}

pub fn exit_fresh(sc: &Syscall, index: usize, ret: i64) {
    if ret == 0 {
        if let Some(m) = sc.path(index).and_then(|p| MetaPath::of(&p.host)) {
            m.remove();
        }
    }
}

/// `fchmod`, `fchmodat`, `fchmodat2`.
pub fn enter_chmod(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let (path, mode) = if sc.nr == nr::FCHMOD {
        (None, sc.args[1])
    } else {
        (Some(1), sc.args[2])
    };
    let mode = mode as u32 & 0o7777;
    let Some(host) = target(t, sc, path, 0) else {
        sc.ext.fake_id0 = PerSyscall::PermErr { always: false };
        sc.need_exit = true;
        return Ok(());
    };
    let real_uid = ctx.ext.fake_id0.real_uid;
    if !in_rootfs(ctx, &host) {
        // The app's own files (a directory bound into the guest) keep a real chmod, so a
        // program written there can be made executable. Anything else is left alone.
        if host_lstat(&host).is_some_and(|st| st.st_uid == real_uid) {
            sc.ext.fake_id0 = PerSyscall::PermErr { always: false };
            sc.need_exit = true;
        } else {
            sc.skip(0);
        }
        return Ok(());
    }
    let Some(st) = host_lstat(&host) else {
        return Ok(());
    };
    let Some(meta_path) = MetaPath::of(&host) else {
        // No room for a meta file name: only the real mode can change.
        host_chmod(&host, mode | owner_bits(is_type(st.st_mode, libc::S_IFDIR)));
        sc.skip(0);
        return Ok(());
    };
    let meta = meta_path.read();
    let cred = &t.ext.fake_id0.cred;
    if !cred.is_root() && meta.is_some_and(|m| m.uid != cred.uid.e) {
        return Err(Errno::EPERM);
    }
    let (uid, gid) = meta.map_or((0, 0), |m| (m.uid, m.gid));
    store(
        &host,
        &meta_path,
        &st,
        meta.is_some(),
        Meta { mode, uid, gid },
    )?;
    sc.skip(0);
    Ok(())
}

/// `fchown`, `fchownat`. Never reaches the kernel: the real user can't give files away.
pub fn enter_chown(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let (path, ids) = if sc.nr == nr::FCHOWN {
        (None, 1)
    } else {
        (Some(1), 2)
    };
    let (uid_arg, gid_arg) = (sc.args[ids] as u32, sc.args[ids + 1] as u32);
    let cred = &t.ext.fake_id0.cred;
    let Some(host) = target(t, sc, path, 0) else {
        sc.skip(0);
        return Ok(());
    };
    let st = host_lstat(&host).ok_or_else(Errno::last)?;
    let meta_path = if in_rootfs(ctx, &host) {
        MetaPath::of(&host)
    } else {
        None
    };
    let Some(meta_path) = meta_path else {
        // Outside the rootfs, or no room for a meta file name: the file keeps the owner `stat`
        // shows, so only the changes the kernel would allow without changing it succeed.
        let real = &ctx.ext.fake_id0;
        let shown_uid = if st.st_uid == real.real_uid {
            cred.uid.s
        } else {
            st.st_uid
        };
        let shown_gid = if st.st_gid == real.real_gid {
            cred.gid.s
        } else {
            st.st_gid
        };
        let keeps = |arg: u32, shown: u32| arg == UNSET || arg == shown;
        if (cred.is_root() && !in_rootfs(ctx, &host))
            || (keeps(uid_arg, shown_uid) && keeps(gid_arg, shown_gid))
        {
            sc.skip(0);
            return Ok(());
        }
        return Err(Errno::EPERM);
    };
    let meta = meta_path.read();
    let cur = meta.unwrap_or(Meta {
        mode: st.st_mode & 0o7777,
        uid: 0,
        gid: 0,
    });
    let uid = if uid_arg == UNSET { cur.uid } else { uid_arg };
    let gid = if gid_arg == UNSET { cur.gid } else { gid_arg };
    if !cred.is_root() {
        let owner = meta.is_none_or(|m| m.uid == cred.uid.e);
        if !owner || uid != cur.uid || (gid != cur.gid && !cred.in_group(gid, true)) {
            return Err(Errno::EPERM);
        }
    }
    let mut mode = cur.mode;
    if !is_type(st.st_mode, libc::S_IFDIR) {
        mode &= !(libc::S_ISUID);
        if mode & libc::S_IXGRP != 0 {
            mode &= !(libc::S_ISGID);
        }
    }
    store(
        &host,
        &meta_path,
        &st,
        meta.is_some(),
        Meta { mode, uid, gid },
    )?;
    sc.skip(0);
    Ok(())
}

/// Makes `host` show `want`. A file that has a meta file keeps it up to date; one without
/// (from the rootfs tarball) only gets one when a real chmod can't say it all: another owner, or
/// a mode without the owner's read and write bits, which the real user needs to keep.
fn store(
    host: &Path,
    meta_path: &MetaPath,
    st: &libc::stat,
    has_meta: bool,
    want: Meta,
) -> Result<()> {
    let plain = !has_meta && want.uid == 0 && want.gid == 0;
    if is_type(st.st_mode, libc::S_IFLNK) {
        return if plain {
            Ok(())
        } else {
            meta_path.write(&Meta {
                mode: 0o777,
                ..want
            })
        };
    }
    let real = want.mode | owner_bits(is_type(st.st_mode, libc::S_IFDIR));
    let chmod_ok = st.st_mode & 0o7777 == real || host_chmod(host, real);
    if plain && real == want.mode && chmod_ok {
        return Ok(());
    }
    meta_path.write(&want)
}

/// `faccessat`, `faccessat2`: the real check passes for the real user, so check the fake ids
/// against the meta file first.
pub fn enter_access(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let want = sc.args[2] as u32 & 7;
    if want == 0 {
        return Ok(());
    }
    let flags = if sc.nr == nr::FACCESSAT2 {
        sc.args[3]
    } else {
        0
    };
    let Some(host) = target(t, sc, Some(1), 0) else {
        return Ok(());
    };
    if !in_rootfs(ctx, &host) {
        return Ok(());
    }
    let Some(meta) = MetaPath::of(&host).and_then(|m| m.read()) else {
        return Ok(());
    };
    let cred = &t.ext.fake_id0.cred;
    let fs = flags & AT_EACCESS != 0;
    let is_dir =
        want & 1 != 0 && host_lstat(&host).is_some_and(|st| is_type(st.st_mode, libc::S_IFDIR));
    if !cred.permits(fs, &meta, is_dir, want) {
        return Err(Errno::EACCES);
    }
    if !cred.is_root() {
        check_dirs(ctx, cred, &host, 0)?;
    }
    Ok(())
}

/// `utimensat`: setting times to now needs ownership or write permission, setting them to
/// anything else needs ownership.
pub fn enter_utimensat(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let cred = &t.ext.fake_id0.cred;
    if cred.is_root() {
        return Ok(());
    }
    let only_now = match sc.args[2] {
        0 => true,
        addr => {
            let ts: [i64; 4] = mem::read_pod(t.pid, addr)?;
            let now_or_omit = |ns: i64| ns == UTIME_NOW || ns == UTIME_OMIT;
            now_or_omit(ts[1]) && now_or_omit(ts[3])
        }
    };
    let Some(host) = target(t, sc, Some(1), 0) else {
        return Ok(());
    };
    if !in_rootfs(ctx, &host) {
        return Ok(());
    }
    let Some(meta) = MetaPath::of(&host).and_then(|m| m.read()) else {
        return Ok(());
    };
    if meta.uid == cred.uid.fs {
        return Ok(());
    }
    if !only_now {
        return Err(Errno::EPERM);
    }
    if !cred.permits(true, &meta, false, 2) {
        return Err(Errno::EACCES);
    }
    Ok(())
}

/// The `struct open_how` of `openat2`, as many bytes as the guest says it has (the kernel
/// rejects sizes it doesn't know). `None` when it is too small or too big to bother.
fn read_open_how(pid: i32, addr: u64, size: u64) -> Option<Vec<u8>> {
    if !(24..=4096).contains(&size) {
        return None;
    }
    let mut how = vec![0u8; size as usize];
    mem::read(pid, addr, &mut how).ok()?;
    Some(how)
}
