//! A trap of Android's policy must not cost a program its own SIGSYS handler (see `src/ext/android.rs`),
//! and that handler must not see what PRoot does for the program. Runs on arm64 Linux, where the test plays Android: it traps
//! `clone3`, as Android does up to version 14, and starts itself in PRoot.

#![cfg(all(target_os = "linux", target_arch = "aarch64"))]

use std::mem::zeroed;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::Command;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Tells the test that it is the program in PRoot, and which one.
const GUEST: &str = "SIGSYS_GUEST";
/// Marks the traps of the program's own filter, like Chromium does.
const MARK: u32 = 7;
/// An exit code of PRoot for a program that a SIGSYS ended.
const KILLED: i32 = 128 + libc::SIGSYS;

static TRAPS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn on_trap(_: i32, _: *mut libc::siginfo_t, context: *mut libc::c_void) {
    TRAPS.fetch_add(1, Relaxed);
    let context = context.cast::<libc::ucontext_t>();
    unsafe { (*context).uc_mcontext.regs[0] = 0 };
}

fn set_handler(handler: libc::sighandler_t) {
    unsafe {
        let mut action: libc::sigaction = zeroed();
        action.sa_sigaction = handler;
        action.sa_flags = libc::SA_SIGINFO;
        assert_eq!(libc::sigaction(libc::SIGSYS, &action, null_mut()), 0);
    }
}

/// From now on, this system call is a trap.
fn trap(number: i64, data: u32) -> std::io::Result<()> {
    let step = |code, jt, jf, k| libc::sock_filter { code, jt, jf, k };
    let mut filter = [
        step(0x20, 0, 0, 0),
        step(0x15, 0, 1, number as u32),
        step(0x06, 0, 0, libc::SECCOMP_RET_TRAP | data),
        step(0x06, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    let set = unsafe {
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
        libc::prctl(
            libc::PR_SET_SECCOMP,
            libc::SECCOMP_MODE_FILTER,
            &raw const program,
        )
    };
    match set {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// What `pthread_create` of glibc does first.
fn clone3_with_all_blocked() {
    unsafe {
        let (mut all, mut before): (libc::sigset_t, libc::sigset_t) = (zeroed(), zeroed());
        libc::sigfillset(&mut all);
        libc::sigprocmask(libc::SIG_SETMASK, &all, &mut before);
        let result = libc::syscall(libc::SYS_clone3, 0, 0);
        let error = std::io::Error::last_os_error().raw_os_error();
        libc::sigprocmask(libc::SIG_SETMASK, &before, null_mut());
        assert_eq!((result, error), (-1, Some(libc::ENOSYS)));
    }
}

/// Makes a system call that only the handler lets pass.
fn is_handled() -> bool {
    let before = TRAPS.load(Relaxed);
    let result = unsafe { libc::syscall(libc::SYS_sethostname, null::<u8>(), 0) };
    result == 0 && TRAPS.load(Relaxed) == before + 1
}

/// PRoot opens a file for a `shmat`, which the program's own filter may not like.
fn attach_shared_memory() {
    unsafe {
        let id = libc::shmget(libc::IPC_PRIVATE, 4096, libc::IPC_CREAT | 0o600);
        assert!(id >= 0);
        trap(libc::SYS_openat, MARK).unwrap();
        let at = libc::shmat(id, null(), 0);
        let error = std::io::Error::last_os_error().raw_os_error();
        assert_eq!((at as isize, error), (-1, Some(libc::EACCES)));
        assert_eq!(TRAPS.load(Relaxed), 0);
        // One that the program asked for is its own business.
        let file = libc::open(c"/".as_ptr(), libc::O_RDONLY);
        assert_eq!((file, TRAPS.load(Relaxed)), (0, 1));
    }
}

fn guest(name: &str) {
    let handler = on_trap as *const () as libc::sighandler_t;
    match name {
        "no handler" => {}
        "removed" => {
            set_handler(handler);
            set_handler(libc::SIG_DFL);
        }
        _ => set_handler(handler),
    }
    if name == "shared memory" {
        return attach_shared_memory();
    }
    trap(libc::SYS_sethostname, MARK).unwrap();
    if name == "fork" {
        unsafe {
            let child = libc::fork();
            if child == 0 {
                clone3_with_all_blocked();
                libc::_exit(i32::from(!is_handled()));
            }
            let mut status = 0;
            libc::waitpid(child, &mut status, 0);
            assert_eq!(status, 0, "the child died");
        }
    }
    for _ in 0..3 {
        clone3_with_all_blocked();
        assert!(is_handled());
    }
}

/// Runs one of the guests in PRoot. Returns its exit code.
fn run(name: &str) -> Option<i32> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_proot-rs"));
    command
        .env("PROOT_LOADER", env!("CARGO_BIN_EXE_proot-rs-loader"))
        .env("PROOT_TMP_DIR", std::env::temp_dir())
        .env(GUEST, name)
        .args(["-r", "/"])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "keeps_the_handler", "--test-threads=1"]);
    unsafe { command.pre_exec(|| trap(libc::SYS_clone3, 0)) };
    let status = command.status().unwrap();
    assert_eq!(status.signal(), None);
    status.code()
}

#[test]
fn keeps_the_handler() {
    if let Ok(name) = std::env::var(GUEST) {
        return guest(&name);
    }
    for name in ["handler", "fork", "shared memory"] {
        assert_eq!(run(name), Some(0), "{name}");
    }
    // A program that doesn't want to handle it must not get a handler.
    for name in ["no handler", "removed"] {
        assert_eq!(run(name), Some(KILLED), "{name}");
    }
}
