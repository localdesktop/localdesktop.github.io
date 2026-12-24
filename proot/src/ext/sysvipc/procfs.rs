//! `/proc/sysvipc/{shm,sem,msg}` list the emulated objects: an `open` of one of them is
//! redirected to a snapshot written to the temporary directory and unlinked once opened.

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::{msg, sem, shm};
use crate::arch::nr;
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::syscall::Syscall;
use crate::tracee::Tracee;

pub fn enter_post(ctx: &Ctx, t: &Tracee, sc: &mut Syscall) -> Result<()> {
    if !matches!(sc.nr, nr::OPENAT | nr::OPENAT2) {
        return Ok(());
    }
    let Some(i) = sc.paths.iter().position(|p| p.index == 1) else {
        return Ok(());
    };
    let Ok(name) = sc.paths[i].guest.strip_prefix("/proc/sysvipc") else {
        return Ok(());
    };
    let mut table = String::new();
    match name.as_os_str().as_bytes() {
        b"shm" => shm::proc_table(ctx, t, &mut table),
        b"sem" => sem::proc_table(ctx, &mut table),
        b"msg" => msg::proc_table(ctx, &mut table),
        _ => return Ok(()),
    }
    let snapshot = snapshot_path(&ctx.cfg.tmp_dir, t.pid);
    std::fs::write(&snapshot, table).map_err(|_| Errno(libc::ENOMEM))?;
    let addr = sc.push_cstr(t.pid, snapshot.as_os_str().as_bytes())?;
    sc.set_arg(1, addr);
    sc.paths[i].host = snapshot.clone();
    sc.ext.sysvipc.snapshot = Some(snapshot);
    sc.need_exit = true;
    Ok(())
}

/// After the guest's `open`, the snapshot is only needed through its descriptor.
pub fn exit(sc: &mut Syscall) {
    if let Some(snapshot) = sc.ext.sysvipc.snapshot.take() {
        let _ = std::fs::remove_file(snapshot);
    }
}

fn snapshot_path(tmp_dir: &Path, pid: i32) -> PathBuf {
    tmp_dir.join(format!(".ldproot-sysvipc-{}-{pid}", std::process::id()))
}

/// Removes snapshots left by tracers that are gone (killed between a guest's `open` and its exit
/// stop), and with `own` those of this tracer, whose guests were killed in the same window.
pub fn sweep(tmp_dir: &Path, own: bool) {
    let me = std::process::id() as i32;
    let Ok(entries) = std::fs::read_dir(tmp_dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(rest) = name.as_bytes().strip_prefix(b".ldproot-sysvipc-") else {
            continue;
        };
        let pid = rest
            .split(|&c| c == b'-')
            .next()
            .and_then(|p| std::str::from_utf8(p).ok()?.parse::<i32>().ok());
        let dead = |p: i32| unsafe { libc::kill(p, 0) } != 0 && Errno::last() == Errno(libc::ESRCH);
        if pid.is_some_and(|p| p > 0 && ((own && p == me) || dead(p))) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}
