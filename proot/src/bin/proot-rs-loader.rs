//! The guest program loader. The tracer turns every guest `execve` into an `execve` of this
//! static, freestanding binary (Android allows executing it: it ships in the APK's native library
//! directory), then hands it a load script in x0. The loader opens and maps the program and its
//! interpreter as the script says, fixes the auxiliary vector and jumps to the entry point with
//! the stack the kernel built for the original argv and envp. No libc, no allocation.
#![no_std]
#![no_main]

#[path = "../fast/inside.rs"]
mod inside;
#[path = "../execve/loadscript.rs"]
mod loadscript;
#[path = "../fast/msm.rs"]
mod msm;
#[path = "../ext/fake_id0/record.rs"]
mod record;
#[path = "../fast/shared.rs"]
mod shared;

use core::arch::{asm, global_asm};
use core::ffi::c_void;
use core::ptr::{read_volatile, write_volatile};

use loadscript::{Inside, Mmap, Open, StackExec, Start};
use shared::{Here, Shared, AREA, AREAS_ADDRESS, HERE_ADDRESS, SHARED_ADDRESS, THREADS};

const SYS_OPENAT: u64 = 56;
const SYS_CLOSE: u64 = 57;
const SYS_WRITE: u64 = 64;
const SYS_EXIT_GROUP: u64 = 94;
const SYS_PRCTL: u64 = 167;
const SYS_MMAP: u64 = 222;
const SYS_MPROTECT: u64 = 226;

const AT_FDCWD: u64 = -100i64 as u64;
const O_RDONLY_CLOEXEC: u64 = 0o2000000;
const PROT_READ: u64 = 1;
const PROT_WRITE: u64 = 2;
const PROT_EXEC: u64 = 4;
const PROT_RWX: u64 = 7;
const PROT_GROWSDOWN: u64 = 0x0100_0000;
const MAP_PRIVATE_FIXED: u64 = 0x02 | 0x10;
const MAP_SHARED_FIXED: u64 = 0x01 | 0x10;
const MAP_PRIVATE: u64 = 0x02;
/// Most of it is never used.
const MAP_ANONYMOUS: u64 = 0x20 | 0x4000;
const PR_SET_NAME: u64 = 15;

const AT_NULL: u64 = 0;
const AT_PHDR: u64 = 3;
const AT_PHENT: u64 = 4;
const AT_PHNUM: u64 = 5;
const AT_BASE: u64 = 7;
const AT_ENTRY: u64 = 9;
const AT_EXECFN: u64 = 31;

/// Exit status when the script can't be carried out, the same as PRoot's loader.
const FAILURE: u64 = 182;

// The tracer leaves the script address in x0 and a 16-byte aligned sp below the script.
global_asm!(
    ".globl _start",
    ".type _start, %function",
    "_start:",
    "mov x29, xzr",
    "mov x30, xzr",
    "b {main}",
    main = sym main,
);

#[inline(always)]
unsafe fn syscall(nr: u64, a0: u64, a1: u64, a2: u64, a3: u64, a4: u64, a5: u64) -> u64 {
    let ret;
    asm!(
        "svc 0",
        in("x8") nr,
        inlateout("x0") a0 => ret,
        in("x1") a1,
        in("x2") a2,
        in("x3") a3,
        in("x4") a4,
        in("x5") a5,
        options(nostack),
    );
    ret
}

fn failed(ret: u64) -> bool {
    ret > -4096i64 as u64
}

fn die(msg: &[u8]) -> ! {
    unsafe {
        syscall(SYS_WRITE, 2, b"proot loader: ".as_ptr() as u64, 14, 0, 0, 0);
        syscall(SYS_WRITE, 2, msg.as_ptr() as u64, msg.len() as u64, 0, 0, 0);
        syscall(SYS_EXIT_GROUP, FAILURE, 0, 0, 0, 0, 0);
    }
    loop {
        core::hint::spin_loop();
    }
}

unsafe extern "C" fn main(script: *const u64) -> ! {
    if script.is_null() {
        die(b"this program is started by proot, not directly\n");
    }
    let mut cursor = script;
    let mut fd = u64::MAX;
    loop {
        match *cursor {
            loadscript::OPEN => {
                let s = &*(cursor as *const Open);
                if fd != u64::MAX {
                    syscall(SYS_CLOSE, fd, 0, 0, 0, 0, 0);
                }
                fd = syscall(SYS_OPENAT, AT_FDCWD, s.path, O_RDONLY_CLOEXEC, 0, 0, 0);
                if failed(fd) {
                    die(b"can't open the program\n");
                }
                cursor = cursor.add(loadscript::words::<Open>());
            }
            loadscript::MMAP_FILE => {
                map_file(&*(cursor as *const Mmap), fd);
                cursor = cursor.add(loadscript::words::<Mmap>());
            }
            loadscript::MMAP_ANON => {
                let m = &*(cursor as *const Mmap);
                let flags = MAP_PRIVATE_FIXED | MAP_ANONYMOUS;
                if syscall(SYS_MMAP, m.addr, m.length, m.prot, flags, u64::MAX, 0) != m.addr {
                    die(b"can't map the program\n");
                }
                cursor = cursor.add(loadscript::words::<Mmap>());
            }
            loadscript::STACK_EXEC => {
                let s = &*(cursor as *const StackExec);
                // Best effort, like the kernel with READ_IMPLIES_EXEC: SELinux may refuse it.
                syscall(SYS_MPROTECT, s.start, 1, PROT_RWX | PROT_GROWSDOWN, 0, 0, 0);
                cursor = cursor.add(loadscript::words::<StackExec>());
            }
            loadscript::INSIDE => {
                let s = &*(cursor as *const Inside);
                // Before anything else, so that what the kernel maps from now on is near.
                let access = PROT_READ | PROT_EXEC;
                let flags = MAP_PRIVATE | MAP_ANONYMOUS;
                let stubs = syscall(SYS_MMAP, 0, s.page, access, flags, u64::MAX, 0);
                if !failed(stubs) && prepare(s.path) {
                    let entry = inside::enter as *const () as u64;
                    *(HERE_ADDRESS as *mut Here) = Here { entry, stubs };
                }
                cursor = cursor.add(loadscript::words::<Inside>());
            }
            loadscript::START => start(&*(cursor as *const Start), fd),
            _ => die(b"bad load script\n"),
        }
    }
}

/// Maps what [`inside`] needs.
unsafe fn prepare(path: u64) -> bool {
    let fd = syscall(SYS_OPENAT, AT_FDCWD, path, O_RDONLY_CLOEXEC, 0, 0, 0);
    if failed(fd) {
        return false;
    }
    let (at, len) = (SHARED_ADDRESS, core::mem::size_of::<Shared>() as u64);
    let shared = syscall(SYS_MMAP, at, len, PROT_READ, MAP_SHARED_FIXED, fd, 0);
    syscall(SYS_CLOSE, fd, 0, 0, 0, 0, 0);
    let (at, len) = (AREAS_ADDRESS, THREADS as u64 * AREA);
    let access = PROT_READ | PROT_WRITE;
    let flags = MAP_PRIVATE_FIXED | MAP_ANONYMOUS;
    shared == SHARED_ADDRESS && syscall(SYS_MMAP, at, len, access, flags, u64::MAX, 0) == at
}

unsafe fn map_file(m: &Mmap, fd: u64) {
    // Zeroing the end of a read-only segment needs a writable mapping for a moment.
    let writable = m.clear_length == 0 || m.prot & PROT_WRITE != 0;
    let prot = if writable {
        m.prot
    } else {
        m.prot | PROT_WRITE
    };
    if syscall(
        SYS_MMAP,
        m.addr,
        m.length,
        prot,
        MAP_PRIVATE_FIXED,
        fd,
        m.offset,
    ) != m.addr
    {
        die(b"can't map the program\n");
    }
    if m.clear_length != 0 {
        fill(
            (m.addr + m.length - m.clear_length) as *mut u8,
            0,
            m.clear_length as usize,
        );
    }
    if !writable {
        syscall(SYS_MPROTECT, m.addr, m.length, m.prot, 0, 0, 0);
    }
}

unsafe fn start(s: &Start, fd: u64) -> ! {
    if fd != u64::MAX {
        syscall(SYS_CLOSE, fd, 0, 0, 0, 0, 0);
    }

    // Right after execve the stack holds argc, argv[], NULL, envp[], NULL, auxv[].
    let sp = s.stack_pointer as *mut u64;
    let argc = *sp as usize;
    let argv = sp.add(1);
    let mut p = argv.add(argc + 1);
    while *p != 0 {
        p = p.add(1);
    }
    p = p.add(1);
    while *p != AT_NULL {
        let value = p.add(1);
        match *p {
            AT_PHDR => *value = s.at_phdr,
            AT_PHENT => *value = s.at_phent,
            AT_PHNUM => *value = s.at_phnum,
            AT_ENTRY => *value = s.at_entry,
            AT_BASE => *value = s.at_base,
            AT_EXECFN => *value = execfn(*value as *mut u8, s.execfn as *const u8, argc, argv),
            _ => {}
        }
        p = p.add(2);
    }

    syscall(
        SYS_PRCTL,
        PR_SET_NAME,
        basename(s.execfn as *const u8) as u64,
        0,
        0,
        0,
        0,
    );

    asm!(
        "mov sp, x1",
        "mov x0, xzr",
        "br x2",
        in("x1") s.stack_pointer,
        in("x2") s.entry_point,
        options(noreturn),
    );
}

/// The `AT_EXECFN` value: the kernel's copy of the file name (the loader's host path, at the top
/// of the stack) rewritten in place with the guest path when it fits, else `argv[0]` like PRoot.
/// The script itself is below the program's stack pointer and gets overwritten.
unsafe fn execfn(kernel: *mut u8, guest: *const u8, argc: usize, argv: *const u64) -> u64 {
    let len = strlen(guest);
    if !kernel.is_null() && len <= strlen(kernel) {
        for i in 0..=len {
            write_volatile(kernel.add(i), *guest.add(i));
        }
        return kernel as u64;
    }
    if argc > 0 {
        *argv
    } else {
        kernel as u64
    }
}

unsafe fn strlen(s: *const u8) -> usize {
    let mut n = 0;
    while read_volatile(s.add(n)) != 0 {
        n += 1;
    }
    n
}

unsafe fn basename(s: *const u8) -> *const u8 {
    let mut base = s;
    let mut p = s;
    while *p != 0 {
        if *p == b'/' && *p.add(1) != 0 {
            base = p.add(1);
        }
        p = p.add(1);
    }
    base
}

unsafe fn fill(dst: *mut u8, byte: u8, n: usize) {
    for i in 0..n {
        write_volatile(dst.add(i), byte);
    }
}

// The compiler may emit calls to these. Volatile accesses keep it from turning the loops back
// into calls to themselves.

#[no_mangle]
unsafe extern "C" fn memset(dst: *mut c_void, c: i32, n: usize) -> *mut c_void {
    fill(dst as *mut u8, c as u8, n);
    dst
}

#[no_mangle]
unsafe extern "C" fn memcpy(dst: *mut c_void, src: *const c_void, n: usize) -> *mut c_void {
    let (d, s) = (dst as *mut u8, src as *const u8);
    for i in 0..n {
        write_volatile(d.add(i), read_volatile(s.add(i)));
    }
    dst
}

#[no_mangle]
unsafe extern "C" fn memmove(dst: *mut c_void, src: *const c_void, n: usize) -> *mut c_void {
    if (dst as usize) <= (src as usize) {
        return memcpy(dst, src, n);
    }
    let (d, s) = (dst as *mut u8, src as *const u8);
    let mut i = n;
    while i > 0 {
        i -= 1;
        write_volatile(d.add(i), read_volatile(s.add(i)));
    }
    dst
}

#[no_mangle]
unsafe extern "C" fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> i32 {
    let (a, b) = (a as *const u8, b as *const u8);
    for i in 0..n {
        let (x, y) = (read_volatile(a.add(i)), read_volatile(b.add(i)));
        if x != y {
            return x as i32 - y as i32;
        }
    }
    0
}

#[no_mangle]
unsafe extern "C" fn bcmp(a: *const c_void, b: *const c_void, n: usize) -> i32 {
    memcmp(a, b, n)
}

/// libcore is built with unwinding and refers to this even with `panic = "abort"`.
#[no_mangle]
extern "C" fn rust_eh_personality() {}

/// Asked for what the CPU can do by the atomics, on some targets. They do without an answer.
#[no_mangle]
extern "C" fn getauxval(_kind: u64) -> u64 {
    0
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    die(b"internal error\n")
}
