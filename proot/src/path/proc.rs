//! The `/proc` links the tracer emulates: `self` and `thread-self` name the tracee, and
//! `<pid>/{exe,cwd,root}` of a traced process name guest paths, not the loader or host paths.

use std::os::unix::ffi::OsStrExt;

use super::binding::under;
use crate::ctx::Ctx;
use crate::errno::Result;
use crate::ext::namespaces;
use crate::tracee::Tracee;

pub enum Action {
    /// Not emulated: read the link on the host.
    Default,
    /// The link points at this guest path, to be canonicalised further.
    Canon(Vec<u8>),
    /// `/proc/<pid>/fd/<n>` or `/proc/<pid>/ns/<name>`: kept as is when final, the kernel follows it
    /// (it may be a pipe, a socket or a deleted file).
    Keep,
}

fn is_number(s: &[u8]) -> bool {
    !s.is_empty() && s.iter().all(u8::is_ascii_digit)
}

fn parse_id(s: &[u8]) -> Option<i32> {
    if !is_number(s) {
        return None;
    }
    std::str::from_utf8(s).ok()?.parse().ok().filter(|&n| n > 0)
}

/// What a `/proc` directory below `/proc` is about.
enum Dir {
    /// `/proc/<pid>` or `/proc/<pid>/task/<tid>`, with the id that owns the links.
    Process { id: i32, thread: bool },
    /// `/proc/<pid>/fd` or `/proc/<pid>/task/<tid>/fd`.
    Fds,
    Namespaces,
}

fn classify(rest: &[u8]) -> Option<Dir> {
    let mut parts = rest.split(|&c| c == b'/').skip(1);
    let pid = parse_id(parts.next()?)?;
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (None, ..) => Some(Dir::Process {
            id: pid,
            thread: false,
        }),
        (Some(b"fd"), None, ..) => Some(Dir::Fds),
        (Some(b"ns"), None, ..) => Some(Dir::Namespaces),
        (Some(b"task"), Some(tid), None, _) => Some(Dir::Process {
            id: parse_id(tid)?,
            thread: true,
        }),
        (Some(b"task"), Some(tid), Some(b"fd"), None) => parse_id(tid).map(|_| Dir::Fds),
        _ => None,
    }
}

/// A traced thread for `/proc/<id>` (`thread`: `/proc/<pid>/task/<id>`).
fn find<'a>(ctx: &'a Ctx, t: &'a Tracee, id: i32, thread: bool) -> Option<&'a Tracee> {
    if t.pid == id || (!thread && t.tgid == id) {
        return Some(t);
    }
    ctx.tracees.get(&id).or_else(|| {
        if thread {
            None
        } else {
            ctx.tracees.values().find(|o| o.tgid == id)
        }
    })
}

/// Emulates `readlink(base/comp)` for a host path `base` at or below `/proc`.
pub fn readlink(ctx: &Ctx, t: &Tracee, base: &[u8], comp: &[u8]) -> Result<Action> {
    let Some(rest) = under(b"/proc", base) else {
        return Ok(Action::Default);
    };
    if rest.is_empty() {
        return Ok(match comp {
            b"self" => Action::Canon(t.tgid.to_string().into_bytes()),
            b"thread-self" => Action::Canon(format!("{}/task/{}", t.tgid, t.pid).into_bytes()),
            _ => Action::Default,
        });
    }
    match classify(rest) {
        Some(Dir::Fds) if is_number(comp) => Ok(Action::Keep),
        Some(Dir::Namespaces) => Ok(Action::Keep),
        Some(Dir::Process { id, thread }) => {
            let Some(owner) = find(ctx, t, id, thread) else {
                return Ok(Action::Default);
            };
            Ok(match comp {
                b"exe" if !owner.exe.as_os_str().is_empty() => {
                    Action::Canon(owner.exe.as_os_str().as_bytes().to_vec())
                }
                b"cwd" => Action::Canon(super::guest_cwd_bytes(ctx.cfg_of(owner), owner.pid)?),
                b"root" => Action::Canon(b"/".to_vec()),
                _ => Action::Default,
            })
        }
        _ => Ok(Action::Default),
    }
}

/// The content `readlink` must return for canonical guest path `guest` (final component not
/// followed), when the tracer emulates it. `self` and `thread-self` stay relative like the
/// kernel's; a `/proc/self/...` bind reads as a symlink to its host path.
pub fn emulated_link(ctx: &Ctx, t: &Tracee, guest: &[u8]) -> Result<Option<Vec<u8>>> {
    if let Some((host, _)) = super::binding::proc_self_bind(ctx.cfg_of(t), guest, t) {
        return Ok(Some(host.to_vec()));
    }
    let path = super::binding::to_host(ctx.cfg_of(t), guest);
    let Some(slash) = path.iter().rposition(|&c| c == b'/') else {
        return Ok(None);
    };
    let (base, comp) = (&path[..slash.max(1)], &path[slash + 1..]);
    if base == format!("/proc/{}/fd", t.tgid).as_bytes() {
        let opened = parse_id(comp).and_then(|fd| namespaces::opened(t, fd));
        return Ok(opened.map(|(guest, _)| guest.as_os_str().as_bytes().to_vec()));
    }
    match readlink(ctx, t, base, comp)? {
        Action::Canon(target) => Ok(Some(target)),
        _ => Ok(None),
    }
}
