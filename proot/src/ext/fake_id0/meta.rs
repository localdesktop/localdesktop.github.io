//! Meta files: `DIR/.proot-meta-file.NAME.meta` holds the mode, owner and group the guest gave
//! `DIR/NAME`, as three decimal lines (`755\n0\n0\n`, the mode's octal digits written as a decimal
//! number). Byte-compatible with PRoot's `--root-id` (`helper_functions.c`), so installs made with
//! it keep their metadata.

use std::ffi::CStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub use super::record::{parse, Meta, SUFFIX, TAG};

const CAP: usize = libc::PATH_MAX as usize + 1;
const NAME_MAX: usize = 255;
/// Meta files are opened without following a symlink or blocking on a FIFO the guest put there.
const SAFE: i32 = libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC;

/// The NUL-terminated meta path of a host path, built on the stack.
pub struct MetaPath {
    buf: [u8; CAP],
    len: usize,
}

impl MetaPath {
    /// `None` when the result would not fit in `PATH_MAX` or its name in `NAME_MAX`.
    pub fn of(path: &Path) -> Option<MetaPath> {
        let mut p = path.as_os_str().as_bytes();
        // "dir/" and "dir/." name "dir": its meta file goes next to it, not inside it.
        while p.len() > 1 && (p.ends_with(b"/") || p.ends_with(b"/.")) {
            p = &p[..p.len() - 1];
        }
        let dir = dir_of(p);
        let name = match p.iter().rposition(|&b| b == b'/') {
            Some(i) => &p[i + 1..],
            None => p,
        };
        let slash = usize::from(dir != b"/");
        let len = dir.len() + slash + TAG.len() + name.len() + SUFFIX.len();
        if len >= libc::PATH_MAX as usize || TAG.len() + name.len() + SUFFIX.len() > NAME_MAX {
            return None;
        }
        let mut m = MetaPath {
            buf: [0; CAP],
            len: 0,
        };
        m.push(dir);
        if slash == 1 {
            m.push(b"/");
        }
        m.push(TAG);
        m.push(name);
        m.push(SUFFIX);
        Some(m)
    }

    fn push(&mut self, s: &[u8]) {
        self.buf[self.len..self.len + s.len()].copy_from_slice(s);
        self.len += s.len();
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    pub fn as_path(&self) -> &Path {
        Path::new(std::ffi::OsStr::from_bytes(self.as_bytes()))
    }

    pub fn as_cstr(&self) -> &CStr {
        CStr::from_bytes_with_nul(&self.buf[..=self.len]).expect("no interior NUL in a path")
    }

    /// Reads the meta file. `None` when there is none, or it is not a regular file.
    pub fn read(&self) -> Option<Meta> {
        let fd = self.open(libc::O_RDONLY)?;
        let mut buf = [0u8; 64];
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        unsafe { libc::close(fd) };
        Some(parse(&buf[..n.max(0) as usize]))
    }

    /// Opens the meta file if it is a regular file.
    fn open(&self, flags: i32) -> Option<i32> {
        let fd =
            unsafe { libc::open(self.as_cstr().as_ptr(), flags | SAFE, 0o666 as libc::c_uint) };
        if fd < 0 {
            return None;
        }
        let mut st = unsafe { std::mem::zeroed::<libc::stat>() };
        if unsafe { libc::fstat(fd, &mut st) } == 0 && st.st_mode & libc::S_IFMT == libc::S_IFREG {
            return Some(fd);
        }
        unsafe { libc::close(fd) };
        None
    }

    /// Writes `meta` exactly as PRoot's `write_meta_file` does (the caller applies the umask).
    /// Anything but a regular file in its place is replaced.
    pub fn write(&self, meta: &Meta) -> crate::Result<()> {
        let text = format(meta);
        let fd = match self.open(libc::O_WRONLY | libc::O_CREAT) {
            Some(fd) => fd,
            None => {
                self.remove();
                self.open(libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)
                    .ok_or_else(crate::Errno::last)?
            }
        };
        let n = unsafe {
            libc::ftruncate(fd, 0);
            libc::write(fd, text.as_ptr().cast(), text.len())
        };
        let err = crate::Errno::last();
        unsafe { libc::close(fd) };
        if n != text.len() as isize {
            return Err(err);
        }
        Ok(())
    }

    /// Removes the meta file; `false` when there was none.
    pub fn remove(&self) -> bool {
        unsafe { libc::unlink(self.as_cstr().as_ptr()) == 0 }
    }

    /// Renames this meta file to `to`; `false` when there was none.
    pub fn rename_to(&self, to: &MetaPath) -> bool {
        unsafe { libc::rename(self.as_cstr().as_ptr(), to.as_cstr().as_ptr()) == 0 }
    }
}

/// PRoot's `get_dir_path`: the path without its last component (`/` for `/name`).
fn dir_of(p: &[u8]) -> &[u8] {
    if p.len() < 2 {
        return p;
    }
    let mut off = p.len() - 1;
    while off > 1 && p[off] == b'/' {
        off -= 1;
    }
    while off > 1 && p[off] != b'/' {
        off -= 1;
    }
    &p[..off]
}

/// The text PRoot writes: `fprintf("%d\n%d\n%d\n", dtoo(mode), owner, group)`.
pub fn format(meta: &Meta) -> String {
    format!(
        "{}\n{}\n{}\n",
        dtoo(meta.mode as i32),
        meta.uid as i32,
        meta.gid as i32
    )
}

/// Octal value to the decimal number with the same digits (`0o755` to `755`).
pub fn dtoo(mut n: i32) -> i32 {
    let (mut octal, mut i) = (0i32, 1i32);
    while n != 0 {
        octal = octal.wrapping_add((n % 8).wrapping_mul(i));
        n /= 8;
        i = i.wrapping_mul(10);
    }
    octal
}
