//! Answers file lookups in the guest process itself. The loader, which stays mapped, includes this
//! file with `#[path]`; [`crate::fast`] says how syscalls get here. No libc, no allocation.
//!
//! Only what is common and simple is answered: files of the rootfs that exist or don't, reached
//! through folders and symlinks of the rootfs. For everything else ([`Slow`]) the guest makes its
//! syscall after all, which stops at the tracer. As nothing was changed until then, giving up is
//! possible at any point.

use core::arch::global_asm;
use core::mem::{offset_of, size_of, MaybeUninit};
use core::slice::from_raw_parts_mut;

use crate::msm;
use crate::record::{parse, Meta, SUFFIX, TAG};
use crate::shared::{
    below, Shared, Thread, ANSWERED, AREA, AREAS_ADDRESS, NUMBER_BITS, PATH_MAX, SHARED_ADDRESS,
    SHARED_MEMORY, SIGNALS, THREADS,
};
use crate::syscall;

const IOCTL: u64 = 29;
const FACCESSAT: u64 = 48;
const OPENAT: u64 = 56;
const CLOSE: u64 = 57;
const GETDENTS64: u64 = 61;
const READ: u64 = 63;
const PREAD64: u64 = 67;
const READLINKAT: u64 = 78;
const NEWFSTATAT: u64 = 79;
const FSTAT: u64 = 80;
const GETPID: u64 = 172;
const GETUID: u64 = 174;
const GETEUID: u64 = 175;
const GETGID: u64 = 176;
const GETEGID: u64 = 177;
const MUNMAP: u64 = 215;
const MMAP: u64 = 222;
const MPROTECT: u64 = 226;
const STATX: u64 = 291;
const FACCESSAT2: u64 = 439;
const GETCWD: u64 = 17;

const EPERM: i64 = -1;
const ENOENT: i64 = -2;
const EACCES: i64 = -13;
const EINVAL: i64 = -22;

const AT_FDCWD: i32 = -100;
const AT_SYMLINK_NOFOLLOW: u64 = 0x100;
const AT_EACCESS: u64 = 0x200;
const AT_NO_AUTOMOUNT: u64 = 0x800;
const AT_EMPTY_PATH: u64 = 0x1000;
const AT_STATX_SYNC_TYPE: u64 = 0x6000;

const O_ACCMODE: u64 = 3;
const O_CREAT: u64 = 0o100;
const O_NOFOLLOW: u64 = 0o100000;
const O_PATH: u64 = 0o10000000;
const O_TMPFILE: u64 = 0o20000000;
/// `O_NOCTTY | O_NONBLOCK | O_NOFOLLOW | O_CLOEXEC`: it may be anything.
const O_META: u64 = 0o2104400;

const PROT_READ: u64 = 1;
const PROT_WRITE: u64 = 2;
const PROT_EXEC: u64 = 4;
const MAP_PRIVATE: u64 = 0x02;
const MAP_ANONYMOUS: u64 = 0x20;

const S_IFMT: u32 = 0o170000;
const S_IFIFO: u32 = 0o010000;
const S_IFDIR: u32 = 0o040000;
const S_IFREG: u32 = 0o100000;
const S_IFLNK: u32 = 0o120000;
/// What of a mode is the file's own, whatever its meta file says.
const OWN_MODE: u32 = S_IFMT | 0o7000;

const MAX_SYMLINKS: u32 = 40;
/// Names starting with this are hidden, see [`crate::ext::hidden_files`].
const HIDDEN: &[u8] = b".proot";
/// See [`crate::ext::link2symlink`].
const LINKS: &[u8] = b"/.proot.l2s/";
const COUNTER: &[u8] = b".links\0";
const DELETED: &[u8] = b" (deleted)";

// A stub has put x30, x16 and x17 on the guest's stack. Everything else goes there as well, except
// for the vector registers: a goroutine has only some hundred bytes left. The rest happens on the
// stack in the thread's area. The tracer keeps signals from the thread while it is on that one, so
// that no handler of the guest runs on it, or comes here again.
global_asm!(
    ".globl enter",
    ".type enter, %function",
    "enter:",
    // Leaves the flags alone: the guest may use them behind its syscall.
    "lsr x16, x8, #9",
    "cbnz x16, 1f",
    "adrp x17, {numbers}",
    "add x17, x17, :lo12:{numbers}",
    "lsr x16, x8, #6",
    "ldr x16, [x17, x16, lsl #3]",
    "lsr x16, x16, x8",
    "tbnz x16, #0, 2f",
    "1: ldp x16, x17, [sp, #16]",
    "ret",
    "2: sub sp, sp, #256",
    "stp x0, x1, [sp]",
    "stp x2, x3, [sp, #16]",
    "stp x4, x5, [sp, #32]",
    "stp x6, x7, [sp, #48]",
    "stp x8, x9, [sp, #64]",
    "stp x10, x11, [sp, #80]",
    "stp x12, x13, [sp, #96]",
    "stp x14, x15, [sp, #112]",
    "stp x18, x19, [sp, #144]",
    "stp x20, x21, [sp, #160]",
    "stp x22, x23, [sp, #176]",
    "stp x24, x25, [sp, #192]",
    "stp x26, x27, [sp, #208]",
    "stp x28, x29, [sp, #224]",
    "mrs x16, nzcv",
    "stp x30, x16, [sp, #240]",
    "mov x8, #178", // gettid
    "svc #0",
    "and x16, x0, #{thread_mask}",
    "mov x20, #{threads}",
    "movk x20, #{shared}, lsl #32",
    "add x20, x20, x16, lsl #7",
    "ldr w17, [x20]",
    "cmp w17, w0",
    "mov w0, #0",
    "b.ne 3f",
    "mov x17, #{area}",
    "movk x17, #{areas}, lsl #32",
    "add x17, x17, x16, lsl #14",
    "mov x19, sp",
    "mov sp, x17",
    "stp q0, q1, [sp, #-512]!",
    "stp q2, q3, [sp, #32]",
    "stp q4, q5, [sp, #64]",
    "stp q6, q7, [sp, #96]",
    "stp q8, q9, [sp, #128]",
    "stp q10, q11, [sp, #160]",
    "stp q12, q13, [sp, #192]",
    "stp q14, q15, [sp, #224]",
    "stp q16, q17, [sp, #256]",
    "stp q18, q19, [sp, #288]",
    "stp q20, q21, [sp, #320]",
    "stp q22, q23, [sp, #352]",
    "stp q24, q25, [sp, #384]",
    "stp q26, q27, [sp, #416]",
    "stp q28, q29, [sp, #448]",
    "stp q30, q31, [sp, #480]",
    "mov x0, x19",
    "mov x1, x20",
    "bl {answer}",
    "ldp q2, q3, [sp, #32]",
    "ldp q4, q5, [sp, #64]",
    "ldp q6, q7, [sp, #96]",
    "ldp q8, q9, [sp, #128]",
    "ldp q10, q11, [sp, #160]",
    "ldp q12, q13, [sp, #192]",
    "ldp q14, q15, [sp, #224]",
    "ldp q16, q17, [sp, #256]",
    "ldp q18, q19, [sp, #288]",
    "ldp q20, q21, [sp, #320]",
    "ldp q22, q23, [sp, #352]",
    "ldp q24, q25, [sp, #384]",
    "ldp q26, q27, [sp, #416]",
    "ldp q28, q29, [sp, #448]",
    "ldp q30, q31, [sp, #480]",
    "ldp q0, q1, [sp], #512",
    "mov sp, x19",
    "ldr w1, [x20, #{signals}]",
    "cbz w1, 3f",
    "brk #{brk}",
    "3: ldp x30, x16, [sp, #240]",
    "msr nzcv, x16",
    "cbz w0, 4f",
    "add x30, x30, #{answered}",
    "4: ldp x0, x1, [sp]",
    "ldp x2, x3, [sp, #16]",
    "ldp x4, x5, [sp, #32]",
    "ldp x6, x7, [sp, #48]",
    "ldp x8, x9, [sp, #64]",
    "ldp x10, x11, [sp, #80]",
    "ldp x12, x13, [sp, #96]",
    "ldp x14, x15, [sp, #112]",
    "ldp x18, x19, [sp, #144]",
    "ldp x20, x21, [sp, #160]",
    "ldp x22, x23, [sp, #176]",
    "ldp x24, x25, [sp, #192]",
    "ldp x26, x27, [sp, #208]",
    "ldp x28, x29, [sp, #224]",
    "add sp, sp, #256",
    "ldp x16, x17, [sp, #16]",
    "ret",
    // These touch memory the guest gave and that may not be there. The tracer then makes them
    // return -1.
    ".type copy_path, %function",
    "copy_path:",
    "mov x3, #0",
    "5: ldrb w4, [x1, x3]",
    "strb w4, [x0, x3]",
    "cbz w4, 6f",
    "add x3, x3, #1",
    "cmp x3, #{path_max}",
    "b.ne 5b",
    "mov x3, #-1",
    "6: mov x0, x3",
    "ret",
    ".globl copy",
    ".type copy, %function",
    "copy:",
    "7: cbz x2, 8f",
    "sub x2, x2, #1",
    "ldrb w3, [x1, x2]",
    "strb w3, [x0, x2]",
    "b 7b",
    "8: mov x0, #0",
    "ret",
    numbers = sym NUMBER_BITS,
    thread_mask = const THREADS - 1,
    threads = const offset_of!(Shared, threads),
    shared = const SHARED_ADDRESS >> 32,
    area = const AREA,
    areas = const AREAS_ADDRESS >> 32,
    answer = sym answer,
    signals = const offset_of!(Thread, signals),
    brk = const SIGNALS,
    answered = const ANSWERED,
    path_max = const PATH_MAX,
);

const _: () = assert!(size_of::<Thread>() == 1 << 7 && AREA == 1 << 14);
const _: () = assert!(offset_of!(Shared, threads) < 1 << 16);

extern "C" {
    pub fn enter();
    /// Copies the string at `from`. Its length, or -1 when it is too long or not there.
    fn copy_path(to: *mut u8, from: u64) -> i64;
    /// 0, or -1 when some of it is not there.
    pub fn copy(to: *mut u8, from: u64, size: usize) -> i64;
}

/// The tracer has to do it.
struct Slow;
type Answer = Result<i64, Slow>;

/// The registers of the guest, as the entry leaves them on its stack.
#[repr(C)]
struct Frame {
    x: [u64; 32],
}

/// Whether the syscall was answered: its result is in x0 then.
unsafe extern "C" fn answer(frame: &mut Frame, thread: &Thread) -> u64 {
    let area = AREAS_ADDRESS + (thread.tid as usize % THREADS) as u64 * AREA;
    let mut lookup = Lookup {
        shared: &*(SHARED_ADDRESS as *const Shared),
        thread,
        host: &mut *(area as *mut _),
        len: 0,
        rest: &mut *((area + PATH_MAX as u64) as *mut _),
        at: 0,
        end: 0,
        symlinks: 0,
        folder: true,
    };
    let [a, b, c, d, e, f, ..] = frame.x;
    let answer = match frame.x[8] {
        FACCESSAT => lookup.access(a as i32, b, c as u32, 0),
        FACCESSAT2 => lookup.access(a as i32, b, c as u32, d),
        OPENAT => lookup.open(a as i32, b, c),
        GETDENTS64 => Ok(lookup.list(a, b, c)),
        READLINKAT => lookup.readlink(a as i32, b, c, d),
        NEWFSTATAT => lookup.stat(&STAT, a as i32, b, d, 0, c),
        FSTAT => lookup.stat_open(&STAT, a as i32, AT_EMPTY_PATH, 0, b),
        STATX if lookup.shared.statx => lookup.stat(&STATX_FIELDS, a as i32, b, c, d, e),
        IOCTL if b >> 8 & 0xff == b'd'.into() && lookup.shared.gpu => {
            Ok(msm::answer(a, b, c, thread, area, lookup.shared.gpu_chip))
        }
        MMAP if f & SHARED_MEMORY != 0 => msm::map(a, b, c, d, f).ok_or(Slow),
        MMAP if c & PROT_EXEC != 0 => Ok(map_code(a, b, c, d, e, f) as i64),
        // Android refuses to run code from the mapping that the stack is in, which the kernel makes one
        // with the memory next to it. LLVM ignores that and crashes. Here, the stack is another one.
        MPROTECT if (frame as *const _ as u64).wrapping_sub(a) >= b => {
            Ok(syscall(MPROTECT, a, b, c, 0, 0, 0) as i64)
        }
        GETPID => Ok(thread.pid.into()),
        GETUID => Ok(thread.uid.r.into()),
        GETEUID => Ok(thread.uid.e.into()),
        GETGID => Ok(thread.gid.r.into()),
        GETEGID => Ok(thread.gid.e.into()),
        _ => Err(Slow),
    };
    let Ok(result) = answer else { return 0 };
    frame.x[0] = result as u64;
    1
}

/// `mmap` for what is going to run. Android refuses that for files in its shared storage, but not
/// for a copy of them.
pub unsafe fn map_code(at: u64, size: u64, access: u64, flags: u64, file: u64, from: u64) -> u64 {
    let refused = syscall(MMAP, at, size, access, flags, file, from);
    if !matches!(refused as i64, EACCES | EPERM) || flags & MAP_PRIVATE == 0 {
        return refused;
    }
    let (writable, flags) = (PROT_READ | PROT_WRITE, flags | MAP_ANONYMOUS);
    let copy = syscall(MMAP, at, size, writable, flags, u64::MAX, 0);
    if (copy as i64) < 0 {
        return refused;
    }
    let mut done = 0;
    let end = loop {
        match syscall(PREAD64, file, copy + done, size - done, from + done, 0, 0) as i64 {
            some @ 1.. => done += some as u64,
            end => break end,
        }
    };
    if end != 0 || syscall(MPROTECT, copy, size, access, 0, 0, 0) != 0 {
        syscall(MUNMAP, copy, size, 0, 0, 0, 0);
        return refused;
    }
    copy
}

/// Where the kernel puts what we change.
struct Fields {
    syscall: u64,
    mode: usize,
    links: usize,
    uid: usize,
    gid: usize,
}

const STAT: Fields = Fields {
    syscall: NEWFSTATAT,
    mode: 16,
    links: 20,
    uid: 24,
    gid: 28,
};
const STATX_FIELDS: Fields = Fields {
    syscall: STATX,
    mode: 28,
    links: 16,
    uid: 20,
    gid: 24,
};

impl Fields {
    unsafe fn call(&self, fd: i32, path: *const u8, flags: u64, mask: u64, to: u64) -> i64 {
        let (fd, path) = (fd as u64, path as u64);
        if self.syscall == STATX {
            syscall(STATX, fd, path, flags, mask, to, 0) as i64
        } else {
            syscall(NEWFSTATAT, fd, path, to, flags, 0, 0) as i64
        }
    }

    /// The mode has 16 bits in one of them, followed by zeros, and 32 in the other.
    unsafe fn mode(&self, at: u64) -> u32 {
        *((at as usize + self.mode) as *const u16) as u32
    }

    unsafe fn put(&self, field: usize, at: u64, value: u32) {
        *((at as usize + field) as *mut u32) = value;
    }

    unsafe fn get(&self, field: usize, at: u64) -> u32 {
        *((at as usize + field) as *const u32)
    }
}

/// `struct stat`.
#[repr(C)]
struct About {
    device: u64,
    inode: u64,
    mode: u32,
    ids: [u32; 3],
    unused: [u64; 2],
    size: u64,
    rest: [u64; 9],
}

impl About {
    fn is(&self, kind: u32) -> bool {
        self.mode & S_IFMT == kind
    }
}

/// What the last part of a path is.
enum Found {
    Nothing,
    /// A name nobody looked at yet.
    Name,
    /// `/`, `..`, or something followed by a `/`.
    Folder,
}

struct Lookup<'a> {
    shared: &'a Shared,
    thread: &'a Thread,
    /// The host path so far, followed by a NUL.
    host: &'a mut [u8; PATH_MAX],
    len: usize,
    /// What of the guest's path is still to be walked is at `at..end`.
    rest: &'a mut [u8; PATH_MAX],
    at: usize,
    end: usize,
    symlinks: u32,
    /// `host` is known to be a folder.
    folder: bool,
}

impl Lookup<'_> {
    unsafe fn stat(
        &mut self,
        fields: &Fields,
        fd: i32,
        path: u64,
        flags: u64,
        mask: u64,
        to: u64,
    ) -> Answer {
        let known = AT_SYMLINK_NOFOLLOW | AT_NO_AUTOMOUNT | AT_EMPTY_PATH | AT_STATX_SYNC_TYPE;
        if flags & !known != 0 {
            return Err(Slow);
        }
        if flags & AT_EMPTY_PATH != 0 && (path == 0 || self.copy(path)? == 0) {
            return self.stat_open(fields, fd, flags, mask, to);
        }
        self.start(fd, path)?;
        let mut links = None;
        loop {
            match self.walk()? {
                Found::Nothing => return Ok(ENOENT),
                Found::Name => {}
                Found::Folder => self.add(b"/\0")?,
            }
            let host = self.host.as_ptr();
            match fields.call(AT_FDCWD, host, flags | AT_SYMLINK_NOFOLLOW, mask, to) {
                0 => {}
                ENOENT => return Ok(ENOENT),
                _ => return Err(Slow),
            }
            if fields.mode(to) & S_IFMT != S_IFLNK || links.is_some() {
                break;
            }
            let target = self.read_link()?;
            if self.take_hard_link(target) {
                links = Some(self.count()?);
            } else if flags & AT_SYMLINK_NOFOLLOW == 0 {
                self.follow(target)?;
            } else if self.is_ours(self.target(target)) {
                return Err(Slow);
            } else {
                break;
            }
        }
        self.show(fields, to, true, links)
    }

    unsafe fn stat_open(
        &mut self,
        fields: &Fields,
        fd: i32,
        flags: u64,
        mask: u64,
        to: u64,
    ) -> Answer {
        if fd < 0 || fields.call(fd, c"".as_ptr().cast(), flags, mask, to) != 0 {
            return Err(Slow);
        }
        if !self.is_mine(fields, to) {
            return Ok(0);
        }
        self.len = read_fd_path(fd, self.host)?;
        let host = &self.host[..self.len];
        let named = below(self.shared.rootfs.get(), host).is_some() && !host.ends_with(DELETED);
        // It may stand for a camera or a controller.
        if !named && host[0] == b'/' && fields.mode(to) & S_IFMT == S_IFIFO {
            return Err(Slow);
        }
        let links = if self.has_links() {
            Some(self.count()?)
        } else {
            None
        };
        self.show(fields, to, named, links)
    }

    /// Only the real user's files can have meta files, or need their owner hidden.
    unsafe fn is_mine(&self, fields: &Fields, at: u64) -> bool {
        fields.get(fields.uid, at) == self.shared.real_uid
            || fields.get(fields.gid, at) == self.shared.real_gid
    }

    /// Gives what the kernel said about `host` the owner and mode it has for the guest.
    unsafe fn show(&mut self, fields: &Fields, at: u64, named: bool, links: Option<u32>) -> Answer {
        if !self.is_mine(fields, at) {
            return Ok(0);
        }
        let meta = if named { self.meta(self.len)? } else { None };
        if let Some(links) = links {
            fields.put(fields.links, at, links);
        }
        if let Some(meta) = meta {
            fields.put(fields.mode, at, meta.mode | fields.mode(at) & OWN_MODE);
            fields.put(fields.uid, at, meta.uid);
            fields.put(fields.gid, at, meta.gid);
            return Ok(0);
        }
        if fields.get(fields.uid, at) == self.shared.real_uid {
            fields.put(fields.uid, at, self.thread.uid.s);
        }
        if fields.get(fields.gid, at) == self.shared.real_gid {
            fields.put(fields.gid, at, self.thread.gid.s);
        }
        Ok(0)
    }

    unsafe fn access(&mut self, fd: i32, path: u64, want: u32, flags: u64) -> Answer {
        if flags & !AT_EACCESS != 0 || want > 7 {
            return Err(Slow);
        }
        self.start(fd, path)?;
        let Some(about) = self.find()? else {
            return Ok(ENOENT);
        };
        if want == 0 {
            return Ok(0);
        }
        if let Some(meta) = self.meta(self.len)? {
            if !self.permits(&meta, flags & AT_EACCESS != 0, about.is(S_IFDIR), want)?
                || !self.reachable()?
            {
                return Ok(EACCES);
            }
        }
        let host = self.host.as_ptr() as u64;
        match syscall(FACCESSAT, AT_FDCWD as u64, host, want.into(), 0, 0, 0) {
            0 => Ok(0),
            _ => Err(Slow),
        }
    }

    unsafe fn open(&mut self, fd: i32, path: u64, flags: u64) -> Answer {
        if flags & (O_CREAT | O_PATH | O_TMPFILE | O_NOFOLLOW) != 0 {
            return Err(Slow);
        }
        self.start(fd, path)?;
        // Anything else may block, and signals have to wait here.
        match self.find()? {
            None => return Ok(ENOENT),
            Some(it) if it.is(S_IFREG) || it.is(S_IFDIR) => {}
            Some(_) => return Err(Slow),
        }
        if self.has_links() {
            return Err(Slow);
        }
        if self.thread.uid.e != 0 {
            if let Some(meta) = self.meta(self.len)? {
                let want = match flags & O_ACCMODE {
                    1 => 2,
                    2 => 6,
                    _ => 4,
                };
                if !self.reachable()? || !self.permits(&meta, true, false, want)? {
                    return Ok(EACCES);
                }
            }
        }
        let host = self.host.as_ptr() as u64;
        match syscall(OPENAT, AT_FDCWD as u64, host, flags, 0, 0, 0) as i64 {
            fd @ 0.. => Ok(fd),
            _ => Err(Slow),
        }
    }

    unsafe fn readlink(&mut self, fd: i32, path: u64, to: u64, size: u64) -> Answer {
        self.start(fd, path)?;
        match self.walk()? {
            Found::Nothing => return Ok(ENOENT),
            Found::Name => {}
            Found::Folder => return Err(Slow),
        }
        let host = self.host.as_ptr() as u64;
        match syscall(READLINKAT, AT_FDCWD as u64, host, to, size, 0, 0) as i64 {
            len @ 1.. if (len as u64) < size => {
                let target = from_raw_parts_mut(to as *mut u8, len as usize);
                if self.is_ours(target) {
                    return Err(Slow);
                }
                Ok(len)
            }
            error @ (ENOENT | EINVAL) => Ok(error),
            _ => Err(Slow),
        }
    }

    /// `getdents64`. It moved on in the folder, so there is no way back to the tracer.
    unsafe fn list(&mut self, fd: u64, to: u64, size: u64) -> i64 {
        const LENGTH: usize = 16;
        const TYPE: usize = 18;
        const NAME: usize = 19;
        const DT_LNK: u8 = 10;
        loop {
            let len = syscall(GETDENTS64, fd, to, size, 0, 0, 0) as i64;
            if len <= 0 {
                return len;
            }
            let end = to + len as u64;
            let (mut from, mut kept) = (to, to);
            let mut in_rootfs = None;
            while from < end {
                let entry = from as *mut u8;
                let length = *(entry.add(LENGTH) as *const u16) as u64;
                let entry_bytes = from_raw_parts_mut(entry, length as usize);
                if entry_bytes[NAME..].starts_with(HIDDEN)
                    && *in_rootfs.get_or_insert_with(|| {
                        read_fd_path(fd as i32, self.host).is_ok_and(|len| {
                            below(self.shared.rootfs.get(), &self.host[..len]).is_some()
                        })
                    })
                {
                    from += length;
                    continue;
                }
                if entry_bytes[TYPE] == DT_LNK {
                    if let Some((inode, mode)) = self.hard_link(fd, entry.add(NAME)) {
                        *(entry as *mut u64) = inode;
                        entry_bytes[TYPE] = (mode >> 12) as u8;
                    }
                }
                if kept != from {
                    core::ptr::copy(entry, kept as *mut u8, length as usize);
                }
                kept += length;
                from += length;
            }
            if kept != to {
                return (kept - to) as i64;
            }
        }
    }

    /// Inode and mode of the file the symlink `name` in `folder` stands for, if it is a hard link.
    unsafe fn hard_link(&mut self, folder: u64, name: *const u8) -> Option<(u64, u32)> {
        let to = self.host.as_mut_ptr() as u64;
        let len = syscall(READLINKAT, folder, name as u64, to, PATH_MAX as u64, 0, 0) as i64;
        let target = self.host.get(..usize::try_from(len).ok()?)?;
        if len as usize == PATH_MAX || !below(self.shared.rootfs.get(), target)?.starts_with(LINKS)
        {
            return None;
        }
        self.host[len as usize] = 0;
        self.look().ok()?.map(|file| (file.inode, file.mode))
    }

    /// Copies the guest's path to `rest`. Its length.
    unsafe fn copy(&mut self, path: u64) -> Result<usize, Slow> {
        self.at = 0;
        self.end = usize::try_from(copy_path(self.rest.as_mut_ptr(), path)).map_err(|_| Slow)?;
        Ok(self.end)
    }

    /// Copies the guest's path to `rest`, and puts what it is relative to in `host`.
    unsafe fn start(&mut self, fd: i32, path: u64) -> Result<(), Slow> {
        if self.copy(path)? == 0 {
            return Err(Slow);
        }
        let root = self.shared.rootfs.get();
        if self.rest[0] == b'/' {
            self.to_root();
            return Ok(());
        }
        self.len = if fd == AT_FDCWD {
            let len = syscall(
                GETCWD,
                self.host.as_mut_ptr() as u64,
                PATH_MAX as u64,
                0,
                0,
                0,
                0,
            );
            usize::try_from(len as i64 - 1).map_err(|_| Slow)?
        } else {
            read_fd_path(fd, self.host)?
        };
        let host = self.host.get(..self.len).ok_or(Slow)?;
        let guest = below(root, host).ok_or(Slow)?;
        if host.ends_with(DELETED) || self.shared.binds().any(|bind| below(bind, guest).is_some()) {
            return Err(Slow);
        }
        Ok(())
    }

    fn to_root(&mut self) {
        let root = self.shared.rootfs.get();
        self.host[..root.len()].copy_from_slice(root);
        self.len = root.len();
        self.folder = true;
    }

    /// Goes on until the last part of the path, which isn't looked at.
    unsafe fn walk(&mut self) -> Result<Found, Slow> {
        loop {
            while self.at < self.end && self.rest[self.at] == b'/' {
                self.at += 1;
            }
            if self.at == self.end {
                return Ok(Found::Folder);
            }
            let start = self.at;
            while self.at < self.end && self.rest[self.at] != b'/' {
                self.at += 1;
            }
            match &self.rest[start..self.at] {
                b"." => continue,
                b".." => {
                    self.up()?;
                    continue;
                }
                _ => self.down(start)?,
            }
            if self.at == self.end {
                return Ok(Found::Name);
            }
            let free = self.len + 1;
            match self.read_link_at(free) {
                EINVAL => {}
                ENOENT if !self.leads_to_bind() => return Ok(Found::Nothing),
                len @ 1.. => self.follow(len as usize)?,
                _ => return Err(Slow),
            }
        }
    }

    /// `lstat` of `host`.
    unsafe fn look(&self) -> Result<Option<About>, Slow> {
        let mut about = MaybeUninit::<About>::uninit();
        let to = about.as_mut_ptr() as u64;
        match STAT.call(AT_FDCWD, self.host.as_ptr(), AT_SYMLINK_NOFOLLOW, 0, to) {
            0 => Ok(Some(about.assume_init())),
            ENOENT => Ok(None),
            _ => Err(Slow),
        }
    }

    /// Walks to the end, through a symlink there as well.
    unsafe fn find(&mut self) -> Result<Option<About>, Slow> {
        loop {
            match self.walk()? {
                Found::Nothing => return Ok(None),
                Found::Name => {}
                Found::Folder => self.add(b"/\0")?,
            }
            let about = self.look()?;
            if !about.as_ref().is_some_and(|it| it.is(S_IFLNK)) {
                return Ok(about);
            }
            let target = self.read_link()?;
            if !self.take_hard_link(target) {
                self.follow(target)?;
            }
        }
    }

    /// To the part of `rest` from `start` to `at`.
    fn down(&mut self, start: usize) -> Result<(), Slow> {
        let name = &self.rest[start..self.at];
        let end = self.len + 1 + name.len();
        if end >= PATH_MAX {
            return Err(Slow);
        }
        self.host[self.len] = b'/';
        self.host[self.len + 1..end].copy_from_slice(name);
        self.host[end] = 0;
        self.len = end;
        self.folder = false;
        let guest = &self.host[self.shared.rootfs.get().len()..end];
        if self.shared.binds().any(|bind| bind == guest) {
            return Err(Slow);
        }
        Ok(())
    }

    unsafe fn up(&mut self) -> Result<(), Slow> {
        if !self.folder && !self.look()?.is_some_and(|it| it.is(S_IFDIR)) {
            return Err(Slow);
        }
        self.pop();
        Ok(())
    }

    fn pop(&mut self) {
        let root = self.shared.rootfs.get().len();
        let above = self.host[..self.len].iter().rposition(|&byte| byte == b'/');
        self.len = above.unwrap_or(root).max(root);
        self.host[self.len] = 0;
        self.folder = true;
    }

    /// Puts `text` behind `host`, which stays what it is.
    fn add(&mut self, text: &[u8]) -> Result<(), Slow> {
        let behind = self.host.get_mut(self.len..self.len + text.len());
        behind.ok_or(Slow)?.copy_from_slice(text);
        Ok(())
    }

    /// Reads the symlink `host` to behind its NUL, at `free`.
    unsafe fn read_link_at(&mut self, free: usize) -> i64 {
        let (host, size) = (self.host.as_mut_ptr() as u64, (PATH_MAX - free) as u64);
        let to = host + free as u64;
        match syscall(READLINKAT, AT_FDCWD as u64, host, to, size, 0, 0) as i64 {
            // It may be longer.
            len if len as u64 == size => 0,
            len => len,
        }
    }

    unsafe fn read_link(&mut self) -> Result<usize, Slow> {
        match self.read_link_at(self.len + 1) {
            len @ 1.. => Ok(len as usize),
            _ => Err(Slow),
        }
    }

    /// The symlink that was read.
    fn target(&self, len: usize) -> &[u8] {
        let free = self.len + 1;
        self.host.get(free..free + len).unwrap_or_default()
    }

    /// Goes on with the target of the symlink `host`, `len` bytes behind it.
    fn follow(&mut self, len: usize) -> Result<(), Slow> {
        self.symlinks += 1;
        let left = self.end - self.at;
        if self.symlinks > MAX_SYMLINKS || len + left > PATH_MAX || self.is_ours(self.target(len)) {
            return Err(Slow);
        }
        self.rest.copy_within(self.at..self.end, len);
        let free = self.len + 1;
        self.rest[..len].copy_from_slice(&self.host[free..free + len]);
        (self.at, self.end) = (0, len + left);
        if self.rest[0] == b'/' {
            self.to_root();
        } else {
            self.pop();
        }
        Ok(())
    }

    /// Whether the tracer made a symlink with this target, or has to translate it.
    fn is_ours(&self, target: &[u8]) -> bool {
        target.starts_with(self.shared.tmp_dir.get())
            || target.starts_with(self.shared.rootfs.get())
    }

    /// If the symlink that was read is a hard link: goes to its file.
    fn take_hard_link(&mut self, len: usize) -> bool {
        let guest = below(self.shared.rootfs.get(), self.target(len));
        if !guest.is_some_and(|guest| guest.starts_with(LINKS)) {
            return false;
        }
        let free = self.len + 1;
        self.host.copy_within(free..free + len, 0);
        self.host[len] = 0;
        self.len = len;
        true
    }

    /// Whether `host` is where files with hard links are.
    fn has_links(&self) -> bool {
        below(self.shared.rootfs.get(), &self.host[..self.len])
            .is_some_and(|guest| guest.starts_with(LINKS))
    }

    /// How many names the file `host` has.
    unsafe fn count(&mut self) -> Result<u32, Slow> {
        self.add(COUNTER)?;
        let counter = self.look()?;
        self.host[self.len] = 0;
        counter.map(|it| it.size as u32).ok_or(Slow)
    }

    /// Whether a bind is somewhere below `host`: then it is there, whatever the rootfs has.
    fn leads_to_bind(&self) -> bool {
        let guest = &self.host[self.shared.rootfs.get().len()..self.len];
        self.shared.binds().any(|bind| below(guest, bind).is_some())
    }

    /// What the meta file of the first `len` bytes of `host` says. Needs the space of `rest`.
    unsafe fn meta(&mut self, len: usize) -> Result<Option<Meta>, Slow> {
        let path = &self.host[..len];
        let name = path.iter().rposition(|&byte| byte == b'/').ok_or(Slow)? + 1;
        let (folder, name) = path.split_at(name);
        if TAG.len() + name.len() + SUFFIX.len() > 255 {
            return Ok(None);
        }
        let mut end = 0;
        for part in [folder, TAG, name, SUFFIX, b"\0"] {
            let to = self.rest.get_mut(end..end + part.len()).ok_or(Slow)?;
            to.copy_from_slice(part);
            end += part.len();
        }
        let path = self.rest.as_ptr() as u64;
        let fd = syscall(OPENAT, AT_FDCWD as u64, path, O_META, 0, 0, 0) as i64;
        match fd {
            0.. => {}
            ENOENT => return Ok(None),
            _ => return Err(Slow),
        }
        let len = syscall(READ, fd as u64, path, 64, 0, 0, 0) as i64;
        syscall(CLOSE, fd as u64, 0, 0, 0, 0, 0);
        match len {
            1..=64 => Ok(Some(parse(&self.rest[..len as usize]))),
            _ => Err(Slow),
        }
    }

    /// As [`crate::ext::fake_id0::Cred::permits`].
    fn permits(&self, meta: &Meta, fs: bool, is_dir: bool, want: u32) -> Result<bool, Slow> {
        let Thread { uid, gid, .. } = self.thread;
        let (uid, gid) = if fs { (uid.fs, gid.fs) } else { (uid.r, gid.r) };
        let groups = self.thread.groups.get(..self.thread.group_count as usize);
        let in_group = gid == meta.gid || groups.ok_or(Slow)?.contains(&meta.gid);
        Ok(meta.permits(uid, in_group, is_dir, want))
    }

    /// Whether the folders `host` is in let the guest through.
    unsafe fn reachable(&mut self) -> Result<bool, Slow> {
        if self.thread.uid.e == 0 {
            return Ok(true);
        }
        let mut len = self.len;
        loop {
            len = self.host[..len]
                .iter()
                .rposition(|&byte| byte == b'/')
                .ok_or(Slow)?;
            if len < self.shared.rootfs.get().len() {
                return Ok(true);
            }
            if let Some(meta) = self.meta(len)? {
                if !self.permits(&meta, true, true, 1)? {
                    return Ok(false);
                }
            }
        }
    }
}

/// Host path of what is open as `fd`. Its length.
unsafe fn read_fd_path(fd: i32, to: &mut [u8; PATH_MAX]) -> Result<usize, Slow> {
    const FOLDER: &[u8] = b"/proc/thread-self/fd/";
    let mut link = [0u8; FOLDER.len() + 12];
    link[..FOLDER.len()].copy_from_slice(FOLDER);
    let (mut left, mut end) = (u32::try_from(fd).map_err(|_| Slow)?, FOLDER.len());
    let mut size = 1;
    while left / size > 9 {
        size *= 10;
    }
    while size > 0 {
        link[end] = b'0' + (left / size) as u8;
        left %= size;
        size /= 10;
        end += 1;
    }
    let (link, to) = (link.as_ptr() as u64, to.as_mut_ptr() as u64);
    let size = PATH_MAX as u64;
    match syscall(READLINKAT, AT_FDCWD as u64, link, to, size, 0, 0) as i64 {
        len @ 1.. if (len as u64) < size => {
            *((to + len as u64) as *mut u8) = 0;
            Ok(len as usize)
        }
        _ => Err(Slow),
    }
}
