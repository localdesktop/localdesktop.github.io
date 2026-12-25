//! Files of `/proc` whose content the tracer knows better: an `open` gets a snapshot, which is
//! already unlinked and lives until the guest has it open. `/proc/sysvipc/{shm,sem,msg}` list the
//! emulated objects, and `/proc/<pid>/maps` names files as the guest does.

use std::ffi::OsStr;
use std::fs::File;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::rc::Rc;

use crate::arch::nr;
use crate::ctx::Ctx;
use crate::errno::Result;
use crate::ext::{link2symlink, load, sysvipc};
use crate::path;
use crate::sys;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

pub type PerSyscall = Option<Rc<File>>;

pub fn enter_post(ctx: &mut Ctx, t: &Tracee, sc: &mut Syscall) -> Result<()> {
    if !matches!(sc.nr, nr::OPENAT | nr::OPENAT2) {
        return Ok(());
    }
    let Some(i) = sc.paths.iter().position(|p| p.index == 1) else {
        return Ok(());
    };
    let content = if let Some(content) = load::file(ctx, &sc.paths[i].guest) {
        Some(content)
    } else if let Ok(name) = sc.paths[i].host.strip_prefix("/proc") {
        match name.strip_prefix("sysvipc") {
            Ok(kind) => sysvipc::proc_table(ctx, t, kind),
            Err(_) if name.ends_with("maps") => maps(ctx, t, name),
            Err(_) => None,
        }
    } else {
        None
    };
    let Some(content) = content else {
        return Ok(());
    };
    let mut snapshot = File::from(sys::unlinked_file(&ctx.cfg.tmp_dir)?);
    snapshot.write_all(&content)?;
    let path = format!("/proc/{}/fd/{}", std::process::id(), snapshot.as_raw_fd());
    let addr = sc.push_cstr(t.pid, path.as_bytes())?;
    sc.set_arg(1, addr);
    if sc.nr == nr::OPENAT {
        // The path is a link now.
        sc.set_arg(2, sc.args[2] & !(libc::O_NOFOLLOW as u64));
    }
    sc.paths[i].host = path.into();
    sc.ext.procfs = Some(Rc::new(snapshot));
    sc.need_exit = true;
    Ok(())
}

/// `/proc/<name>`, the maps of a traced process.
fn maps(ctx: &Ctx, t: &Tracee, name: &Path) -> Option<Vec<u8>> {
    let pid = name.iter().next()?.to_str()?.parse().ok()?;
    let owner = if pid == t.tgid {
        t
    } else {
        ctx.tracees.get(&pid)?
    };
    let maps = std::fs::read(Path::new("/proc").join(name)).ok()?;
    let mut out = Vec::with_capacity(maps.len());
    for line in maps.split_inclusive(|&c| c == b'\n') {
        let guest = || {
            let at = line.iter().position(|&c| c == b'/')?;
            let file = Path::new(OsStr::from_bytes(line[at..].strip_suffix(b"\n")?));
            let guest = link2symlink::opened_name(ctx, owner, file);
            let guest = guest.or_else(|| path::to_guest(ctx.cfg_of(owner), file))?;
            Some([&line[..at], guest.as_os_str().as_bytes(), b"\n"].concat())
        };
        out.extend(guest().as_deref().unwrap_or(line));
    }
    Some(out)
}
