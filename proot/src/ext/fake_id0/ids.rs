//! Emulated credentials: the `set*id` rules of credentials(7), applied to fake ids.

use super::meta::Meta;
use crate::errno::{Errno, Result};
pub use crate::fast::shared::Ids;

/// `-1`: leave this id unchanged.
const UNSET: u32 = u32::MAX;

impl Ids {
    pub fn all(id: u32) -> Ids {
        Ids {
            r: id,
            e: id,
            s: id,
            fs: id,
        }
    }

    fn any(&self, id: u32) -> bool {
        id == self.r || id == self.e || id == self.s
    }

    /// `setuid`/`setgid`. `privileged`: the caller has `CAP_SETUID`/`CAP_SETGID` (euid 0).
    pub fn set(&mut self, privileged: bool, id: u32) -> Result<()> {
        if privileged {
            *self = Ids::all(id);
        } else if self.any(id) {
            self.e = id;
            self.fs = id;
        } else {
            return Err(Errno::EPERM);
        }
        Ok(())
    }

    /// `setreuid`/`setregid`.
    pub fn set_re(&mut self, privileged: bool, r: u32, e: u32) -> Result<()> {
        let r_ok = r == UNSET || r == self.r || r == self.e;
        let e_ok = e == UNSET || self.any(e);
        if !privileged && !(r_ok && e_ok) {
            return Err(Errno::EPERM);
        }
        let old_r = self.r;
        if r != UNSET {
            self.r = r;
        }
        if e != UNSET {
            self.e = e;
        }
        if r != UNSET || (e != UNSET && e != old_r) {
            self.s = self.e;
        }
        self.fs = self.e;
        Ok(())
    }

    /// `setresuid`/`setresgid`.
    pub fn set_res(&mut self, privileged: bool, r: u32, e: u32, s: u32) -> Result<()> {
        let ok = |id: u32| id == UNSET || self.any(id);
        if !privileged && !(ok(r) && ok(e) && ok(s)) {
            return Err(Errno::EPERM);
        }
        if r != UNSET {
            self.r = r;
        }
        if e != UNSET {
            self.e = e;
            self.fs = e;
        }
        if s != UNSET {
            self.s = s;
        }
        Ok(())
    }

    /// `setfsuid`/`setfsgid`: always returns the previous value, changes it only when allowed.
    pub fn set_fs(&mut self, privileged: bool, fs: u32) -> u32 {
        let old = self.fs;
        if privileged || fs == self.fs || self.any(fs) {
            self.fs = fs;
        }
        old
    }
}

/// The emulated credentials of one tracee.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cred {
    pub uid: Ids,
    pub gid: Ids,
    /// Supplementary groups.
    pub groups: Vec<u32>,
}

impl Default for Cred {
    fn default() -> Self {
        Cred {
            uid: Ids::all(0),
            gid: Ids::all(0),
            groups: Vec::new(),
        }
    }
}

impl Cred {
    /// Has the capabilities of root (`CAP_SETUID`, `CAP_CHOWN`, `CAP_DAC_OVERRIDE`...).
    pub fn is_root(&self) -> bool {
        self.uid.e == 0
    }

    /// `fs`: the filesystem ids (what file access uses), else the real ids (`access(2)`).
    pub fn in_group(&self, gid: u32, fs: bool) -> bool {
        gid == if fs { self.gid.fs } else { self.gid.r } || self.groups.contains(&gid)
    }

    /// Whether the filesystem (or real) ids may access a file with `meta` for `want` (`4` read,
    /// `2` write, `1` execute/search).
    pub fn permits(&self, fs: bool, meta: &Meta, is_dir: bool, want: u32) -> bool {
        let uid = if fs { self.uid.fs } else { self.uid.r };
        meta.permits(uid, self.in_group(meta.gid, fs), is_dir, want)
    }
}
