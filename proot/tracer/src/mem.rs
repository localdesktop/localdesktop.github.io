//! Reading and writing tracee memory: `process_vm_readv`/`writev` when the kernel allows it
//! (`ctx.kernel.process_vm`), else `/proc/<pid>/mem`, else `PTRACE_PEEKDATA`/`POKEDATA`.
//! Writes must work on read-only mappings too (the loader's script area): `/proc/<pid>/mem` and
//! `POKEDATA` force them, `process_vm_writev` doesn't.

use std::ffi::c_void;
use std::fs::OpenOptions;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::errno::{Errno, Result};
use crate::sys;

static PROCESS_VM: AtomicBool = AtomicBool::new(false);

/// Enables `process_vm_readv`/`writev`; set once [`probe_process_vm`] said they work.
pub fn set_process_vm(enabled: bool) {
    PROCESS_VM.store(enabled, Ordering::Relaxed);
}

/// Whether `process_vm_readv` exists and is allowed. Probed in a forked child: on Android the
/// app's seccomp policy may answer an unknown syscall with SIGSYS, which would kill the tracer.
pub fn probe_process_vm() -> bool {
    // SAFETY: the child only makes raw syscalls and `_exit`s.
    unsafe {
        let pid = libc::fork();
        if pid == 0 {
            let src = [1u8; 8];
            let mut dst = [0u8; 8];
            let local = libc::iovec {
                iov_base: dst.as_mut_ptr() as *mut c_void,
                iov_len: 8,
            };
            let remote = libc::iovec {
                iov_base: src.as_ptr() as *mut c_void,
                iov_len: 8,
            };
            let n = libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0);
            libc::_exit(if n == 8 && dst == src { 0 } else { 1 });
        }
        if pid < 0 {
            return false;
        }
        let mut status = 0;
        while libc::waitpid(pid, &mut status, 0) < 0 {
            if Errno::last().0 != libc::EINTR {
                return false;
            }
        }
        libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0
    }
}

fn vm_rw(pid: i32, addr: u64, ptr: *mut u8, len: usize, write: bool) -> Result<usize> {
    let local = libc::iovec {
        iov_base: ptr as *mut c_void,
        iov_len: len,
    };
    let remote = libc::iovec {
        iov_base: addr as *mut c_void,
        iov_len: len,
    };
    // SAFETY: `ptr` is valid for `len` bytes; the remote side is checked by the kernel.
    let n = unsafe {
        if write {
            libc::process_vm_writev(pid, &local, 1, &remote, 1, 0)
        } else {
            libc::process_vm_readv(pid, &local, 1, &remote, 1, 0)
        }
    };
    if n < 0 {
        let e = Errno::last();
        if matches!(e.0, libc::ENOSYS | libc::EPERM) {
            set_process_vm(false);
        }
        return Err(e);
    }
    Ok(n as usize)
}

fn proc_mem(pid: i32, addr: u64, buf: &mut [u8], data: &[u8]) -> Result<()> {
    let write = !data.is_empty();
    let file = OpenOptions::new()
        .read(!write)
        .write(write)
        .open(format!("/proc/{pid}/mem"))?;
    if write {
        file.write_all_at(data, addr)?;
    } else {
        file.read_exact_at(buf, addr)?;
    }
    Ok(())
}

const WORD: usize = 8;

fn peek(pid: i32, addr: u64) -> Result<[u8; WORD]> {
    // The raw syscall stores the word through `data` instead of returning it, so -1 is
    // unambiguous (the libc wrapper is not).
    let mut word = [0u8; WORD];
    // SAFETY: PEEKDATA writes one word to `word`.
    let r = unsafe {
        libc::syscall(
            libc::SYS_ptrace,
            sys::pt::PEEKDATA as libc::c_long,
            pid as libc::c_long,
            addr,
            word.as_mut_ptr(),
        )
    };
    if r < 0 {
        return Err(Errno::last());
    }
    Ok(word)
}

fn poke(pid: i32, addr: u64, word: [u8; WORD]) -> Result<()> {
    sys::ptrace(
        sys::pt::POKEDATA,
        pid,
        addr as usize,
        u64::from_ne_bytes(word) as usize,
    )
    .map(drop)
}

fn ptrace_read(pid: i32, addr: u64, buf: &mut [u8]) -> Result<()> {
    let mut done = 0;
    while done < buf.len() {
        let at = addr + done as u64;
        let base = at & !(WORD as u64 - 1);
        let skip = (at - base) as usize;
        let word = peek(pid, base)?;
        let n = (WORD - skip).min(buf.len() - done);
        buf[done..done + n].copy_from_slice(&word[skip..skip + n]);
        done += n;
    }
    Ok(())
}

fn ptrace_write(pid: i32, addr: u64, data: &[u8]) -> Result<()> {
    let mut done = 0;
    while done < data.len() {
        let at = addr + done as u64;
        let base = at & !(WORD as u64 - 1);
        let skip = (at - base) as usize;
        let n = (WORD - skip).min(data.len() - done);
        let mut word = if n == WORD {
            [0; WORD]
        } else {
            peek(pid, base)?
        };
        word[skip..skip + n].copy_from_slice(&data[done..done + n]);
        poke(pid, base, word)?;
        done += n;
    }
    Ok(())
}

/// Fills `buf` from guest address `addr`.
pub fn read(pid: i32, addr: u64, buf: &mut [u8]) -> Result<()> {
    if buf.is_empty() {
        return Ok(());
    }
    if addr == 0 {
        return Err(Errno::EFAULT);
    }
    if PROCESS_VM.load(Ordering::Relaxed) {
        match vm_rw(pid, addr, buf.as_mut_ptr(), buf.len(), false) {
            Ok(n) if n == buf.len() => return Ok(()),
            Ok(_) => return Err(Errno::EFAULT),
            Err(e) if e.0 == libc::EFAULT || e.0 == libc::ESRCH => return Err(e),
            Err(_) => {}
        }
    }
    proc_mem(pid, addr, buf, &[]).or_else(|_| ptrace_read(pid, addr, buf))
}

pub fn write(pid: i32, addr: u64, data: &[u8]) -> Result<()> {
    if data.is_empty() {
        return Ok(());
    }
    if addr == 0 {
        return Err(Errno::EFAULT);
    }
    if PROCESS_VM.load(Ordering::Relaxed) {
        if let Ok(n) = vm_rw(pid, addr, data.as_ptr() as *mut u8, data.len(), true) {
            if n == data.len() {
                return Ok(());
            }
        }
    }
    proc_mem(pid, addr, &mut [], data).or_else(|_| ptrace_write(pid, addr, data))
}

const PAGE: u64 = crate::arch::PAGE_SIZE;

/// A NUL-terminated string at `addr`, without the NUL. `ENAMETOOLONG` past `max` bytes,
/// `EFAULT` for a null or unmapped pointer.
pub fn read_cstr(pid: i32, addr: u64, max: usize) -> Result<Vec<u8>> {
    if addr == 0 {
        return Err(Errno::EFAULT);
    }
    let mut out = Vec::new();
    let mut chunk = [0u8; 256];
    let mut at = addr;
    loop {
        // Never cross a page boundary in one read: the next page may be unmapped.
        let room = (PAGE - at % PAGE) as usize;
        let len = room.min(chunk.len());
        read(pid, at, &mut chunk[..len])?;
        if let Some(end) = chunk[..len].iter().position(|&c| c == 0) {
            out.extend_from_slice(&chunk[..end]);
            if out.len() > max {
                return Err(Errno::ENAMETOOLONG);
            }
            return Ok(out);
        }
        out.extend_from_slice(&chunk[..len]);
        if out.len() > max {
            return Err(Errno::ENAMETOOLONG);
        }
        at += len as u64;
    }
}

/// A guest path argument (max `PATH_MAX` bytes).
pub fn read_path(pid: i32, addr: u64) -> Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(read_cstr(
        pid,
        addr,
        libc::PATH_MAX as usize,
    )?)))
}

/// A plain-old-data value at `addr`.
pub fn read_pod<T: Copy>(pid: i32, addr: u64) -> Result<T> {
    let mut v = std::mem::MaybeUninit::<T>::uninit();
    let buf = unsafe {
        std::slice::from_raw_parts_mut(v.as_mut_ptr() as *mut u8, std::mem::size_of::<T>())
    };
    read(pid, addr, buf)?;
    Ok(unsafe { v.assume_init() })
}

pub fn write_pod<T: Copy>(pid: i32, addr: u64, v: &T) -> Result<()> {
    let buf =
        unsafe { std::slice::from_raw_parts(v as *const T as *const u8, std::mem::size_of::<T>()) };
    write(pid, addr, buf)
}

/// A NULL-terminated array of pointers (argv/envp) at `addr`.
pub fn read_ptr_array(pid: i32, addr: u64, max: usize) -> Result<Vec<u64>> {
    let mut out = Vec::new();
    if addr == 0 {
        return Ok(out);
    }
    let mut words = [0u64; 32];
    let mut at = addr;
    loop {
        let room = ((PAGE - at % PAGE) / 8).max(1) as usize;
        let n = room.min(words.len());
        // SAFETY: u64 array viewed as bytes.
        let bytes = unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr() as *mut u8, n * 8) };
        read(pid, at, bytes)?;
        for &p in &words[..n] {
            if p == 0 {
                return Ok(out);
            }
            if out.len() >= max {
                return Err(Errno(libc::E2BIG));
            }
            out.push(p);
        }
        at += (n * 8) as u64;
    }
}
