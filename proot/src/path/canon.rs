//! Canonicalisation in the guest's view (port of PRoot's `path/canon.c`): symlinks hold guest
//! paths, `..` stops at the guest `/`, binds are mount points.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use super::binding::{self, detranslate_link, under};
use super::{fs, proc, socket, Follow};
use crate::config::Config;
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::ext::link2symlink;
use crate::tracee::Tracee;

const PATH_MAX: usize = libc::PATH_MAX as usize;
const NAME_MAX: usize = 255;
/// Symlinks one lookup follows in total before `ELOOP`, like the kernel's `total_link_count`.
const MAX_SYMLINKS: u32 = 40;
/// `openat2` `RESOLVE_*` flags the walk enforces.
pub const RESOLVE_NO_XDEV: u64 = 0x01;
pub const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
pub const RESOLVE_NO_SYMLINKS: u64 = 0x04;
pub const RESOLVE_BENEATH: u64 = 0x08;
pub const RESOLVE_IN_ROOT: u64 = 0x10;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Finality {
    NotFinal,
    /// Last component.
    Normal,
    /// Last component followed by `/` (or `..`): must be a directory, symlinks are followed.
    Slash,
    /// Last component is `.`.
    Dot,
}

enum Kind {
    Dir,
    /// A symlink, with its guest target when the tracer already knows it, and its host target.
    Link(Option<Vec<u8>>, Result<Vec<u8>>),
    /// A hard link, with the host path of its file.
    HardLink(Vec<u8>),
    /// Anything else, or a final component that doesn't exist.
    Other,
}

/// `RESOLVE_BENEATH` or `RESOLVE_IN_ROOT`: the lookup stays below `root`, a canonical guest path.
pub struct Scope {
    pub root: Vec<u8>,
    /// Leaving `root` is `EXDEV` (`RESOLVE_BENEATH`) rather than stopping at it.
    pub beneath: bool,
}

/// The mount a guest path is on: binds are mount points, and so are the host's own mounts below
/// a bind. An unknown device matches any.
#[derive(Clone, Copy)]
struct Mount {
    bind: Option<usize>,
    dev: Option<u64>,
}

impl Mount {
    fn same(self, o: Mount) -> bool {
        self.bind == o.bind && (self.dev.is_none() || o.dev.is_none() || self.dev == o.dev)
    }
}

/// State of one lookup across the symlinks it follows.
struct Walk {
    /// Symlinks followed so far.
    followed: u32,
    /// Mount of the current position, for `RESOLVE_NO_XDEV`; `None` until there is one.
    mount: Option<Mount>,
    /// Host path of the file when the current position is a hard link.
    file: Option<Vec<u8>>,
}

pub struct Canon<'a> {
    pub cfg: &'a Config,
    /// The tracee, for `/proc` emulation. `None` while setting up binds.
    pub proc: Option<(&'a Ctx, &'a Tracee)>,
    /// [`RESOLVE_NO_SYMLINKS`] and [`RESOLVE_NO_MAGICLINKS`]: following such a link is `ELOOP`.
    /// [`RESOLVE_NO_XDEV`]: crossing a mount is `EXDEV`.
    pub resolve: u64,
    pub scope: Option<Scope>,
}

impl Canon<'_> {
    /// Canonicalises `user` into `out`. `out` must hold an absolute canonical base when `user`
    /// is relative. Keeps a trailing `/` or `/.` of `user`, as the kernel gives them meaning.
    /// Returns the host path of the file when that is a hard link.
    pub fn run(&self, out: &mut Vec<u8>, user: &[u8], follow: Follow) -> Result<Option<Vec<u8>>> {
        let mut w = Walk {
            followed: 0,
            mount: None,
            file: None,
        };
        if self.xdev() && !out.is_empty() && (self.scope.is_some() || !user.starts_with(b"/")) {
            w.mount = Some(self.mount(out, None));
        }
        let finality = self.walk(out, user, follow, &mut w)?;
        match finality {
            Finality::Slash if out != b"/" => out.push(b'/'),
            Finality::Dot => out.extend_from_slice(if out == b"/" { b"." } else { b"/." }),
            _ => {}
        }
        if out.len() >= PATH_MAX {
            return Err(Errno::ENAMETOOLONG);
        }
        Ok(w.file.filter(|_| finality == Finality::Normal))
    }

    fn xdev(&self) -> bool {
        self.resolve & RESOLVE_NO_XDEV != 0
    }

    fn mount(&self, guest: &[u8], dev: Option<u64>) -> Mount {
        let dev = dev.or_else(|| {
            fs::lstat(&binding::to_host(self.cfg, guest))
                .ok()
                .map(|st| st.st_dev)
        });
        Mount {
            bind: binding::bind_index(self.cfg, guest),
            dev,
        }
    }

    /// Moves to `guest` for `RESOLVE_NO_XDEV`: `EXDEV` when that crosses a mount.
    fn enter_mount(&self, w: &mut Walk, guest: &[u8], dev: Option<u64>) -> Result<()> {
        if !self.xdev() {
            return Ok(());
        }
        let m = self.mount(guest, dev);
        if w.mount.is_some_and(|cur| !cur.same(m)) {
            return Err(Errno::EXDEV);
        }
        w.mount = Some(m);
        Ok(())
    }

    /// An absolute path or symlink: back to `/`, or to the scope's root.
    fn jump_root(&self, out: &mut Vec<u8>, w: &mut Walk) -> Result<()> {
        let root: &[u8] = match &self.scope {
            Some(s) if s.beneath => return Err(Errno::EXDEV),
            Some(s) => &s.root,
            None => b"/",
        };
        self.enter_mount(w, root, None)?;
        out.clear();
        out.extend_from_slice(root);
        Ok(())
    }

    fn walk(
        &self,
        out: &mut Vec<u8>,
        user: &[u8],
        follow: Follow,
        w: &mut Walk,
    ) -> Result<Finality> {
        if user.starts_with(b"/") {
            self.jump_root(out, w)?;
        }
        let mut pos = 0;
        let mut finality = Finality::NotFinal;
        while finality == Finality::NotFinal {
            let (comp, f) = next_component(user, &mut pos)?;
            finality = f;
            match comp {
                b"" => continue,
                b"." => {
                    if finality != Finality::NotFinal {
                        finality = Finality::Dot;
                    }
                    continue;
                }
                b".." => {
                    if finality != Finality::NotFinal {
                        finality = Finality::Slash;
                    }
                    match &self.scope {
                        Some(s) if *out == s.root && s.beneath => return Err(Errno::EXDEV),
                        Some(s) if *out == s.root => continue,
                        _ => {}
                    }
                    pop_component(out);
                    self.enter_mount(w, out, None)?;
                    continue;
                }
                _ => {}
            }

            let base_len = out.len();
            push_component(out, comp)?;
            let (kind, host, dev) = self.kind(out, finality)?;
            self.enter_mount(w, out, dev)?;
            let kept = match finality {
                Finality::Normal => follow != Follow::Yes,
                Finality::Slash => follow == Follow::Parent,
                _ => false,
            };
            w.file = None;
            let (preset, raw) = match kind {
                Kind::Link(preset, raw) if !kept => (preset, raw),
                Kind::HardLink(file) if follow != Follow::Parent => {
                    w.file = Some(file);
                    continue;
                }
                _ => continue,
            };
            if preset.is_none() && socket::is_placeholder(self.cfg, &host) {
                continue;
            }
            w.followed += 1;
            if w.followed > MAX_SYMLINKS || self.resolve & RESOLVE_NO_SYMLINKS != 0 {
                return Err(Errno::ELOOP);
            }

            let from_host = || -> Result<Vec<u8>> {
                let raw = raw?;
                Ok(detranslate_link(self.cfg, &host, &raw).unwrap_or(raw))
            };
            let target = match preset {
                Some(target) => target,
                None => match self.proc_link(&out[..base_len], comp)? {
                    proc::Action::Default => from_host()?,
                    _ if self.resolve & RESOLVE_NO_MAGICLINKS != 0
                        && out[..base_len] != *b"/proc" =>
                    {
                        return Err(Errno::ELOOP);
                    }
                    _ if self.scope.is_some() && out[..base_len] != *b"/proc" => {
                        return Err(Errno::EXDEV)
                    }
                    proc::Action::Canon(target) => target,
                    proc::Action::Keep(path) if finality == Finality::Normal => {
                        *out = path;
                        return Ok(finality);
                    }
                    _ => from_host()?,
                },
            };

            out.truncate(base_len);
            self.walk(out, &target, Follow::Yes, w)?;
            self.kind(out, finality)?;
        }
        Ok(finality)
    }

    fn proc_link(&self, base: &[u8], comp: &[u8]) -> Result<proc::Action> {
        match self.proc {
            Some((ctx, t)) if under(b"/proc", base).is_some() => proc::readlink(ctx, t, base, comp),
            _ => Ok(proc::Action::Default),
        }
    }

    /// Type of guest path `guest`, its host path and the host device it is on. A non-final
    /// component must exist and be a directory or a symlink.
    fn kind(&self, guest: &[u8], finality: Finality) -> Result<(Kind, Vec<u8>, Option<u64>)> {
        if let Some((_, t)) = self.proc {
            if let Some((_, target)) = binding::proc_self_bind(self.cfg, guest, t) {
                return Ok((Kind::Link(Some(target), Ok(Vec::new())), Vec::new(), None));
            }
        }
        let host = binding::to_host(self.cfg, guest);
        if host.len() >= PATH_MAX {
            return Err(Errno::ENAMETOOLONG);
        }
        let st = fs::lstat(&host);
        let dev = st.as_ref().ok().map(|st| st.st_dev);
        let kind = match st.map(|st| st.st_mode & libc::S_IFMT) {
            Ok(t) if t == libc::S_IFDIR => Kind::Dir,
            Ok(t) if t == libc::S_IFLNK => match fs::read_link(&host) {
                // `/proc/<pid>/fd/<n>` leads there as well, but isn't a hard link.
                Ok(target)
                    if under(b"/proc", &host).is_none()
                        && link2symlink::is_linked(self.cfg, OsStr::from_bytes(&target)) =>
                {
                    if finality == Finality::NotFinal {
                        return Err(Errno::ENOTDIR);
                    }
                    Kind::HardLink(target)
                }
                target => Kind::Link(None, target),
            },
            Ok(_) if finality == Finality::NotFinal => return Err(Errno::ENOTDIR),
            Ok(_) => Kind::Other,
            Err(_) if binding::is_mount_ancestor(self.cfg, guest) => Kind::Dir,
            Err(e) if finality == Finality::NotFinal => return Err(e),
            Err(_) => Kind::Other,
        };
        Ok((kind, host, dev))
    }
}

/// Next component of `user` from `*pos`, and whether it is the last one.
fn next_component<'u>(user: &'u [u8], pos: &mut usize) -> Result<(&'u [u8], Finality)> {
    let skip_slashes = |pos: &mut usize| {
        while user.get(*pos) == Some(&b'/') {
            *pos += 1;
        }
    };
    skip_slashes(pos);
    let start = *pos;
    while *pos < user.len() && user[*pos] != b'/' {
        *pos += 1;
    }
    let comp = &user[start..*pos];
    if comp.len() > NAME_MAX {
        return Err(Errno::ENAMETOOLONG);
    }
    let want_dir = *pos < user.len();
    skip_slashes(pos);
    let finality = match (*pos == user.len(), want_dir) {
        (false, _) => Finality::NotFinal,
        (true, true) => Finality::Slash,
        (true, false) => Finality::Normal,
    };
    Ok((comp, finality))
}

fn push_component(out: &mut Vec<u8>, comp: &[u8]) -> Result<()> {
    if out.len() + 1 + comp.len() >= PATH_MAX {
        return Err(Errno::ENAMETOOLONG);
    }
    if out != b"/" {
        out.push(b'/');
    }
    out.extend_from_slice(comp);
    Ok(())
}

/// Drops the last component; `/` stays `/`.
fn pop_component(out: &mut Vec<u8>) {
    let cut = out.iter().rposition(|&c| c == b'/').unwrap_or(0);
    out.truncate(cut.max(1));
}
