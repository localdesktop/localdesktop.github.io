//! The few host filesystem calls path translation makes, on byte paths without allocating a
//! `CString` each time.

use crate::errno::{Errno, Result};

const PATH_MAX: usize = libc::PATH_MAX as usize;

/// Runs `f` with `path` as a NUL-terminated C string.
fn with_cstr<R>(path: &[u8], f: impl FnOnce(*const libc::c_char) -> R) -> Result<R> {
    let mut buf = [0u8; PATH_MAX];
    if path.len() >= PATH_MAX {
        return Err(Errno::ENAMETOOLONG);
    }
    buf[..path.len()].copy_from_slice(path);
    Ok(f(buf.as_ptr().cast()))
}

/// File type bits (`S_IFMT`) of `path`, not following a final symlink.
pub fn lstat_type(path: &[u8]) -> Result<libc::mode_t> {
    Ok(lstat(path)?.st_mode & libc::S_IFMT)
}

pub fn lstat(path: &[u8]) -> Result<libc::stat> {
    stat_with(path, |p, st| unsafe { libc::lstat(p, st) })
}

pub fn stat(path: &[u8]) -> Result<libc::stat> {
    stat_with(path, |p, st| unsafe { libc::stat(p, st) })
}

fn stat_with(
    path: &[u8],
    call: impl FnOnce(*const libc::c_char, *mut libc::stat) -> libc::c_int,
) -> Result<libc::stat> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    let r = with_cstr(path, |p| call(p, st.as_mut_ptr()))?;
    if r < 0 {
        return Err(Errno::last());
    }
    Ok(unsafe { st.assume_init() })
}

/// Content of the symlink at `path`.
pub fn read_link(path: &[u8]) -> Result<Vec<u8>> {
    let mut buf = [0u8; PATH_MAX];
    let n = with_cstr(path, |p| unsafe {
        libc::readlink(p, buf.as_mut_ptr().cast(), buf.len())
    })?;
    if n < 0 {
        return Err(Errno::last());
    }
    let n = n as usize;
    if n >= PATH_MAX {
        return Err(Errno::ENAMETOOLONG);
    }
    Ok(buf[..n].to_vec())
}

pub fn mkdir(path: &[u8], mode: u32) -> Result<()> {
    let r = with_cstr(path, |p| unsafe { libc::mkdir(p, mode as libc::mode_t) })?;
    if r < 0 {
        return Err(Errno::last());
    }
    Ok(())
}

/// Creates an empty regular file; fails if `path` exists.
pub fn create_file(path: &[u8], mode: u32) -> Result<()> {
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC;
    let fd = with_cstr(path, |p| unsafe {
        libc::open(p, flags, mode as libc::c_uint)
    })?;
    if fd < 0 {
        return Err(Errno::last());
    }
    unsafe { libc::close(fd) };
    Ok(())
}
