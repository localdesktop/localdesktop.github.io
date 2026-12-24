//! Host socket paths longer than `sun_path`. Every name lives in the tracer's temporary
//! directory and is derived from host paths only, so every tracer on the same rootfs and
//! temporary directory agrees on it:
//!
//! - `TMP/ldp-HASH(dir)` is a symlink to the socket's directory, and `TMP/ldp-HASH(dir)/NAME`
//!   reaches the socket where it belongs, when that is short enough.
//! - Otherwise `TMP/ldp-HASH(path)` is a symlink to the socket itself. A long name is bound as
//!   `TMP/ldp-HASH(path).s`, then moved to its host path (or, across filesystems, left there with
//!   a symlink at its host path).

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::config::Config;
use crate::errno::{Errno, Result};

/// `sizeof(sun_path)`: a name may fill it without a NUL.
pub const SUN_PATH: usize = 108;
const PREFIX: &str = "ldp-";
const BOUND: &str = ".s";

/// A long name bound in the temporary directory, to move to `host` once `bind` succeeded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingBind {
    pub bound: PathBuf,
    pub host: PathBuf,
    link: PathBuf,
}

fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    })
}

fn link_for(cfg: &Config, of: &Path) -> PathBuf {
    cfg.tmp_dir
        .join(format!("{PREFIX}{:016x}", hash(of.as_os_str().as_bytes())))
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Makes `link` a symlink to `target`, atomically so concurrent tracers never see it missing.
fn ensure_link(link: &Path, target: &Path) -> Result<()> {
    if std::fs::read_link(link).ok().as_deref() == Some(target) {
        return Ok(());
    }
    let tmp = with_suffix(link, &format!(".{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    symlink(target, &tmp).map_err(Errno::from)?;
    std::fs::rename(&tmp, link).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        Errno::from(e)
    })
}

fn fits(p: &Path) -> bool {
    p.as_os_str().len() <= SUN_PATH
}

/// The name to put in `sun_path` for host socket path `host`, and for a `bind` whose name could
/// only be bound in the temporary directory, what to do once it succeeded.
pub fn sun_path(cfg: &Config, host: &Path, bind: bool) -> Result<(PathBuf, Option<PendingBind>)> {
    if fits(host) {
        return Ok((host.to_path_buf(), None));
    }
    if let (Some(dir), Some(name)) = (host.parent(), host.file_name()) {
        let link = link_for(cfg, dir);
        let short = link.join(name);
        if fits(&short) {
            ensure_link(&link, dir)?;
            return Ok((short, None));
        }
    }
    let link = link_for(cfg, host);
    let exists = std::fs::symlink_metadata(host);
    if !bind {
        exists.map_err(Errno::from)?;
        ensure_link(&link, host)?;
        return fits(&link)
            .then_some((link, None))
            .ok_or(Errno::ENAMETOOLONG);
    }
    if exists.is_ok() {
        return Err(Errno(libc::EADDRINUSE));
    }
    if !std::fs::metadata(host.parent().ok_or(Errno::ENOENT)?)?.is_dir() {
        return Err(Errno::ENOTDIR);
    }
    let bound = with_suffix(&link, BOUND);
    if !fits(&bound) {
        return Err(Errno::ENAMETOOLONG);
    }
    let _ = std::fs::remove_file(&bound);
    Ok((
        bound.clone(),
        Some(PendingBind {
            bound,
            host: host.to_path_buf(),
            link,
        }),
    ))
}

/// Whether host path `host` is the symlink [`finish_bind`] leaves when it can't move a socket:
/// the guest sees the socket there, not a symlink to follow.
pub fn is_placeholder(cfg: &Config, host: &[u8]) -> bool {
    if host.len() <= SUN_PATH {
        return false;
    }
    std::fs::read_link(Path::new(std::ffi::OsStr::from_bytes(host))).is_ok_and(|t| {
        t.strip_prefix(&cfg.tmp_dir).is_ok_and(|rest| {
            let name = rest.as_os_str().as_bytes();
            name.starts_with(PREFIX.as_bytes())
                && name.ends_with(BOUND.as_bytes())
                && !name.contains(&b'/')
        })
    })
}

/// `bind` succeeded on [`PendingBind::bound`]: put the socket at its host path.
pub fn finish_bind(p: &PendingBind) {
    if std::fs::rename(&p.bound, &p.host).is_err() && symlink(&p.bound, &p.host).is_err() {
        return;
    }
    let _ = ensure_link(&p.link, &p.host);
}

/// Whether `host` may have names from [`sun_path`] to [`forget`] when it is removed: a socket,
/// or a symlink to one bound in the temporary directory, too long for `sun_path`.
pub fn has_names(host: &Path) -> bool {
    !fits(host)
        && std::fs::symlink_metadata(host).is_ok_and(|md| {
            use std::os::unix::fs::FileTypeExt;
            md.file_type().is_socket() || md.file_type().is_symlink()
        })
}

/// `host`, a socket that had a long name, was removed: so are its names.
pub fn forget(cfg: &Config, host: &Path) {
    let link = link_for(cfg, host);
    if std::fs::read_link(&link).ok().as_deref() == Some(host) {
        let _ = std::fs::remove_file(&link);
    }
    let _ = std::fs::remove_file(with_suffix(&link, BOUND));
}

/// The host path a name from [`sun_path`] stands for; other paths unchanged.
pub fn long_path(cfg: &Config, host: &Path) -> PathBuf {
    let long = || -> Option<PathBuf> {
        let rest = host.strip_prefix(&cfg.tmp_dir).ok()?;
        let mut parts = rest.iter();
        let first = parts.next()?.as_bytes();
        if !first.starts_with(PREFIX.as_bytes()) {
            return None;
        }
        let first = first.strip_suffix(BOUND.as_bytes()).unwrap_or(first);
        let target = std::fs::read_link(
            cfg.tmp_dir
                .join(PathBuf::from(OsString::from_vec(first.to_vec()))),
        )
        .ok()?;
        Some(parts.fold(target, |p, c| p.join(c)))
    };
    long().unwrap_or_else(|| host.to_path_buf())
}

/// Removes what earlier tracers left behind in `tmp_dir`: links to nothing, and long names bound
/// there whose host path no longer leads to them.
pub fn sweep(tmp_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(tmp_dir) else {
        return;
    };
    let old = SystemTime::now() - Duration::from_secs(60);
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.as_bytes();
        if !name.starts_with(PREFIX.as_bytes()) {
            continue;
        }
        let path = e.path();
        let Ok(md) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let fresh = md.modified().map_or(true, |m| m > old);
        if md.file_type().is_symlink() {
            if !fresh && std::fs::metadata(&path).is_err() {
                let _ = std::fs::remove_file(&path);
            }
            continue;
        }
        let Some(link) = name.strip_suffix(BOUND.as_bytes()) else {
            continue;
        };
        if fresh {
            continue;
        }
        let link = tmp_dir.join(PathBuf::from(OsString::from_vec(link.to_vec())));
        let used = std::fs::read_link(&link)
            .and_then(std::fs::read_link)
            .is_ok_and(|t| t == path);
        if !used {
            let _ = std::fs::remove_file(&path);
        }
    }
}
