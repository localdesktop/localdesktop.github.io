//! arm64 specifics: the register file the kernel exposes through `PTRACE_GETREGSET` and the
//! syscall numbers (asm-generic table, the same on Linux and Android).

/// `struct user_pt_regs` from `asm/ptrace.h`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Regs {
    pub x: [u64; 31],
    pub sp: u64,
    pub pc: u64,
    pub pstate: u64,
}

impl Regs {
    /// The syscall number register at a syscall or seccomp stop.
    pub fn nr(&self) -> i64 {
        self.x[8] as i64
    }

    /// Argument `i` (0..6) at a syscall-enter or seccomp stop. At a syscall-exit stop x0 already
    /// holds the result: use the copy saved in [`crate::syscall::Syscall`].
    pub fn arg(&self, i: usize) -> u64 {
        self.x[i]
    }

    pub fn set_arg(&mut self, i: usize, v: u64) {
        self.x[i] = v;
    }

    /// The return value at a syscall-exit stop.
    pub fn ret(&self) -> i64 {
        self.x[0] as i64
    }

    pub fn set_ret(&mut self, v: i64) {
        self.x[0] = v as u64;
    }

    /// At a ptrace syscall stop the arm64 kernel puts 0 (enter) or 1 (exit) in x7 and restores it
    /// on resume (see `tracehook_report_syscall` in `arch/arm64/kernel/ptrace.c`).
    pub fn syscall_stop_is_exit(&self) -> bool {
        self.x[7] == 1
    }
}

/// Where the loader maps memory for what the tracer hands the kernel, with a slot for each thread.
/// Below `sp` may be someone else's: Go gives its threads stacks of 2 KB, right next to each other.
/// Not between 0x10_0000_0000 and 0x20_0000_0000, where AddressSanitizer has its shadow memory.
pub const SCRATCH_ADDRESS: u64 = 0x2f_0000_0000;
/// Enough for the two longest paths.
pub const SCRATCH_SLOT: u64 = 2 * 4096;
pub const SCRATCH_SLOTS: u64 = 2048;

/// Without a slot, bytes the tracer leaves untouched below the guest's stack pointer before it puts its own
/// data there. arm64 has no red zone, but signal handlers and the loader may be mid-flight.
pub const STACK_SCRATCH_GAP: u64 = 1024;

/// The address the loader is linked at, far from where guest executables and the kernel's
/// mmap base land, so it never collides with a non-PIE guest program.
pub const LOADER_ADDRESS: u64 = 0x20_0000_0000;

pub const PAGE_SIZE: u64 = 4096;

/// Syscall numbers. Every syscall the tracer handles is named here, so the code never depends
/// on which ones the `libc` crate happens to export for Android.
pub mod nr {
    pub const SETXATTR: i64 = 5;
    pub const LSETXATTR: i64 = 6;
    pub const FSETXATTR: i64 = 7;
    pub const GETXATTR: i64 = 8;
    pub const LGETXATTR: i64 = 9;
    pub const FGETXATTR: i64 = 10;
    pub const LISTXATTR: i64 = 11;
    pub const LLISTXATTR: i64 = 12;
    pub const FLISTXATTR: i64 = 13;
    pub const REMOVEXATTR: i64 = 14;
    pub const LREMOVEXATTR: i64 = 15;
    pub const FREMOVEXATTR: i64 = 16;
    pub const GETCWD: i64 = 17;
    pub const DUP: i64 = 23;
    pub const DUP3: i64 = 24;
    pub const FCNTL: i64 = 25;
    pub const INOTIFY_ADD_WATCH: i64 = 27;
    pub const IOCTL: i64 = 29;
    pub const MKNODAT: i64 = 33;
    pub const MKDIRAT: i64 = 34;
    pub const UNLINKAT: i64 = 35;
    pub const SYMLINKAT: i64 = 36;
    pub const LINKAT: i64 = 37;
    pub const RENAMEAT: i64 = 38;
    pub const UMOUNT2: i64 = 39;
    pub const MOUNT: i64 = 40;
    pub const PIVOT_ROOT: i64 = 41;
    pub const STATFS: i64 = 43;
    pub const FSTATFS: i64 = 44;
    pub const TRUNCATE: i64 = 45;
    pub const FTRUNCATE: i64 = 46;
    pub const FACCESSAT: i64 = 48;
    pub const CHDIR: i64 = 49;
    pub const FCHDIR: i64 = 50;
    pub const CHROOT: i64 = 51;
    pub const FCHMOD: i64 = 52;
    pub const FCHMODAT: i64 = 53;
    pub const FCHOWNAT: i64 = 54;
    pub const FCHOWN: i64 = 55;
    pub const OPENAT: i64 = 56;
    pub const CLOSE: i64 = 57;
    pub const GETDENTS64: i64 = 61;
    pub const READ: i64 = 63;
    pub const PPOLL: i64 = 73;
    pub const READLINKAT: i64 = 78;
    pub const NEWFSTATAT: i64 = 79;
    pub const FSTAT: i64 = 80;
    pub const UTIMENSAT: i64 = 88;
    pub const ACCT: i64 = 89;
    pub const CAPGET: i64 = 90;
    pub const CAPSET: i64 = 91;
    pub const PERSONALITY: i64 = 92;
    pub const EXIT: i64 = 93;
    pub const EXIT_GROUP: i64 = 94;
    pub const WAITID: i64 = 95;
    pub const UNSHARE: i64 = 97;
    pub const SET_ROBUST_LIST: i64 = 99;
    pub const PTRACE: i64 = 117;
    pub const KILL: i64 = 129;
    pub const TKILL: i64 = 130;
    pub const TGKILL: i64 = 131;
    pub const RT_SIGACTION: i64 = 134;
    pub const RT_SIGPROCMASK: i64 = 135;
    pub const SETREGID: i64 = 143;
    pub const SETGID: i64 = 144;
    pub const SETREUID: i64 = 145;
    pub const SETUID: i64 = 146;
    pub const SETRESUID: i64 = 147;
    pub const GETRESUID: i64 = 148;
    pub const SETRESGID: i64 = 149;
    pub const GETRESGID: i64 = 150;
    pub const SETFSUID: i64 = 151;
    pub const SETFSGID: i64 = 152;
    pub const GETGROUPS: i64 = 158;
    pub const SETGROUPS: i64 = 159;
    pub const UNAME: i64 = 160;
    pub const SETHOSTNAME: i64 = 161;
    pub const SETDOMAINNAME: i64 = 162;
    pub const UMASK: i64 = 166;
    pub const PRCTL: i64 = 167;
    pub const GETPID: i64 = 172;
    pub const GETPPID: i64 = 173;
    pub const GETUID: i64 = 174;
    pub const GETEUID: i64 = 175;
    pub const GETGID: i64 = 176;
    pub const GETEGID: i64 = 177;
    pub const GETTID: i64 = 178;
    pub const MSGGET: i64 = 186;
    pub const MSGCTL: i64 = 187;
    pub const MSGRCV: i64 = 188;
    pub const MSGSND: i64 = 189;
    pub const SEMGET: i64 = 190;
    pub const SEMCTL: i64 = 191;
    pub const SEMTIMEDOP: i64 = 192;
    pub const SEMOP: i64 = 193;
    pub const SHMGET: i64 = 194;
    pub const SHMCTL: i64 = 195;
    pub const SHMAT: i64 = 196;
    pub const SHMDT: i64 = 197;
    pub const SOCKET: i64 = 198;
    pub const BIND: i64 = 200;
    pub const ACCEPT: i64 = 202;
    pub const CONNECT: i64 = 203;
    pub const GETSOCKNAME: i64 = 204;
    pub const GETPEERNAME: i64 = 205;
    pub const SENDTO: i64 = 206;
    pub const RECVFROM: i64 = 207;
    pub const SETSOCKOPT: i64 = 208;
    pub const GETSOCKOPT: i64 = 209;
    pub const SENDMSG: i64 = 211;
    pub const RECVMSG: i64 = 212;
    pub const RECVMMSG: i64 = 243;
    pub const SETNS: i64 = 268;
    pub const SENDMMSG: i64 = 269;
    pub const BRK: i64 = 214;
    pub const MUNMAP: i64 = 215;
    pub const CLONE: i64 = 220;
    pub const EXECVE: i64 = 221;
    pub const MMAP: i64 = 222;
    pub const SWAPON: i64 = 224;
    pub const SWAPOFF: i64 = 225;
    pub const MPROTECT: i64 = 226;
    pub const ACCEPT4: i64 = 242;
    pub const WAIT4: i64 = 260;
    pub const FANOTIFY_MARK: i64 = 263;
    pub const NAME_TO_HANDLE_AT: i64 = 264;
    pub const RENAMEAT2: i64 = 276;
    pub const SECCOMP: i64 = 277;
    pub const MEMFD_CREATE: i64 = 279;
    pub const EXECVEAT: i64 = 281;
    pub const STATX: i64 = 291;
    pub const OPEN_TREE: i64 = 428;
    pub const MOVE_MOUNT: i64 = 429;
    pub const FSOPEN: i64 = 430;
    pub const FSPICK: i64 = 433;
    pub const CLONE3: i64 = 435;
    pub const CLOSE_RANGE: i64 = 436;
    pub const OPENAT2: i64 = 437;
    pub const FACCESSAT2: i64 = 439;
    pub const MOUNT_SETATTR: i64 = 442;
    pub const LANDLOCK_CREATE_RULESET: i64 = 444;
    pub const FCHMODAT2: i64 = 452;
    pub const STATMOUNT: i64 = 457;
    pub const LISTMOUNT: i64 = 458;
    pub const SETXATTRAT: i64 = 463;
    pub const GETXATTRAT: i64 = 464;
    pub const LISTXATTRAT: i64 = 465;
    pub const REMOVEXATTRAT: i64 = 466;
    pub const OPEN_TREE_ATTR: i64 = 467;
    pub const FILE_GETATTR: i64 = 468;
    pub const FILE_SETATTR: i64 = 469;

    /// Highest syscall number the seccomp filter knows about. Anything above runs untraced.
    pub const MAX: i64 = 512;
}
