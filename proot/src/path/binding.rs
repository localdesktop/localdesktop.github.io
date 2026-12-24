//! Mapping canonical paths between the guest and the host through the rootfs and the binds.

use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::config::{Bind, Config};
use crate::tracee::Tracee;

pub fn bytes(p: &Path) -> &[u8] {
    p.as_os_str().as_bytes()
}

/// The part of `path` after `prefix` (`""` or starting with `/`) when `path` is `prefix` or
/// below it. `prefix` is normalised (no trailing `/` unless it is `/`).
pub fn under<'p>(prefix: &[u8], path: &'p [u8]) -> Option<&'p [u8]> {
    if prefix == b"/" {
        return match path {
            b"/" => Some(b""),
            [b'/', ..] => Some(path),
            _ => None,
        };
    }
    let rest = path.strip_prefix(prefix)?;
    match rest {
        [] | [b'/', ..] => Some(rest),
        _ => None,
    }
}

/// `base` followed by `rest` as returned by [`under`].
pub fn join(base: &[u8], rest: &[u8]) -> Vec<u8> {
    if rest.is_empty() {
        return base.to_vec();
    }
    if base == b"/" {
        return rest.to_vec();
    }
    let mut v = Vec::with_capacity(base.len() + rest.len());
    v.extend_from_slice(base);
    v.extend_from_slice(rest);
    v
}

/// The bind that covers guest path `guest`: the longest guest prefix, the later one on a tie.
fn guest_bind<'c>(cfg: &'c Config, guest: &[u8]) -> Option<(&'c Bind, usize)> {
    let mut best: Option<(&Bind, usize)> = None;
    for b in &cfg.binds {
        let prefix = bytes(&b.guest);
        if under(prefix, guest).is_some() && best.is_none_or(|(_, len)| prefix.len() >= len) {
            best = Some((b, prefix.len()));
        }
    }
    best
}

/// Index in `cfg.binds` of the bind that covers `guest`, `None` for the rootfs: the mount a
/// guest path is on.
pub fn bind_index(cfg: &Config, guest: &[u8]) -> Option<usize> {
    let (b, _) = guest_bind(cfg, guest)?;
    cfg.binds.iter().position(|o| std::ptr::eq(o, b))
}

pub fn to_host(cfg: &Config, guest: &[u8]) -> Vec<u8> {
    if let Some((b, _)) = guest_bind(cfg, guest) {
        let rest = under(bytes(&b.guest), guest).unwrap_or_default();
        return join(bytes(&b.host), rest);
    }
    let rest = under(b"/", guest).unwrap_or(guest);
    join(bytes(&cfg.rootfs), rest)
}

/// Guest path whose host path is `host`. Candidates in PRoot's order: the rootfs, then the binds
/// by longest host prefix (the earlier one on a tie). A candidate that another bind shadows
/// (e.g. `ROOTFS/proc/.loadavg` bound over `/proc/loadavg`) is skipped when a later candidate
/// maps back to `host`.
pub fn to_guest(cfg: &Config, host: &[u8]) -> Option<Vec<u8>> {
    let mut first = None;
    if let Some(rest) = under(bytes(&cfg.rootfs), host) {
        let guest = join(b"/", rest);
        if to_host(cfg, &guest) == host {
            return Some(guest);
        }
        first = Some(guest);
    }
    let mut binds: Vec<&Bind> = cfg
        .binds
        .iter()
        .filter(|b| under(bytes(&b.host), host).is_some())
        .collect();
    binds.sort_by_key(|b| std::cmp::Reverse(bytes(&b.host).len()));
    for b in binds {
        let rest = under(bytes(&b.host), host).unwrap_or_default();
        let guest = join(bytes(&b.guest), rest);
        if to_host(cfg, &guest) == host {
            return Some(guest);
        }
        first.get_or_insert(guest);
    }
    first
}

/// The bind (not the rootfs) whose host side holds `host`, longest host prefix first.
fn host_bind<'c>(cfg: &'c Config, host: &[u8]) -> Option<&'c Bind> {
    cfg.binds
        .iter()
        .filter(|b| under(bytes(&b.host), host).is_some())
        .min_by_key(|b| std::cmp::Reverse(bytes(&b.host).len()))
}

/// Guest view of the content of the symlink at host path `referrer`, or `None` when it stays as
/// is. Like PRoot: links under `/proc` point at host paths by design; an absolute link into the
/// rootfs loses the rootfs prefix; a link inside a bind that points into the same bind is moved
/// to the bind's guest side.
pub fn detranslate_link(cfg: &Config, referrer: &[u8], target: &[u8]) -> Option<Vec<u8>> {
    if !target.starts_with(b"/") {
        return None;
    }
    let new = if under(b"/proc", referrer).is_some() || under(bytes(&cfg.rootfs), target).is_some()
    {
        to_guest(cfg, target)
    } else {
        let b = host_bind(cfg, referrer)?;
        if host_bind(cfg, target).map(|t| std::ptr::eq(t, b)) != Some(true) {
            return None;
        }
        Some(join(bytes(&b.guest), under(bytes(&b.host), target)?))
    };
    new.filter(|n| n != target)
}

/// True when something is bound at `guest` or below: it resolves as a directory even when the
/// rootfs lacks it, or Android doesn't let us look at it (see `canonical_host`).
pub fn leads_to_mount(cfg: &Config, guest: &[u8]) -> bool {
    cfg.binds
        .iter()
        .any(|b| under(guest, bytes(&b.guest)).is_some())
}

/// Binds whose host side is `/proc/self/...` (or the tracer's own `/proc/<pid>/...`) mean the
/// guest process, not the tracer, like symlinks would: when `guest` is such a bind's guest path,
/// returns the bind's host path and the guest path it stands for, e.g. `/dev/fd` ->
/// (`/proc/self/fd`, `/proc/<tgid>/fd`).
pub fn proc_self_bind<'c>(
    cfg: &'c Config,
    guest: &[u8],
    t: &Tracee,
) -> Option<(&'c [u8], Vec<u8>)> {
    let b = cfg.binds.iter().rev().find(|b| bytes(&b.guest) == guest)?;
    let host = bytes(&b.host);
    let rest = under(b"/proc", host)?.strip_prefix(b"/")?;
    let (first, tail) = rest.split_at(rest.iter().position(|&c| c == b'/').unwrap_or(rest.len()));
    let mut target = match first {
        b"self" => format!("/proc/{}", t.tgid).into_bytes(),
        b"thread-self" => format!("/proc/{}/task/{}", t.tgid, t.pid).into_bytes(),
        _ if first == std::process::id().to_string().as_bytes() => {
            format!("/proc/{}", t.tgid).into_bytes()
        }
        _ => return None,
    };
    target.extend_from_slice(tail);
    Some((host, target))
}
