//! Starts the first guest process and runs the ptrace event loop until it exits.
//!
//! Start: fork; the child stops itself, installs the seccomp filter, `chdir`s to the host path
//! of `cfg.cwd` and `execve`s the guest command by its guest path (the trapped `execve` goes
//! through [`crate::execve`] like any other). The parent `PTRACE_SEIZE`s it with
//! `TRACESYSGOOD | TRACEFORK | TRACEVFORK | TRACECLONE | TRACEEXEC | TRACESECCOMP | EXITKILL`.
//!
//! Loop: `waitpid(-1, __WALL)`; for each stop take the tracee out of `ctx.tracees`, dispatch, write
//! back changed registers (and the syscall number through [`crate::sys::set_syscall_nr`]), put it
//! back, and resume with `PTRACE_SYSCALL` when `t.sys` is set (exit stop needed) or
//! `PTRACE_CONT` otherwise. Signal-delivery stops pass the signal on (except SIGSYS that
//! [`crate::ext::android::on_sigsys`] handled); group-stops are resumed with `PTRACE_LISTEN`.
//! New children may report their first stop before the parent's fork event: both orders work.
//! When the first process exits, every remaining tracee is killed and its status is returned
//! (128 + signal when killed by a signal).
//!
//! Without seccomp (old or unusual kernels) every syscall stops at enter and exit; x7 tells
//! which (see [`crate::arch::Regs::syscall_stop_is_exit`]), which also covers kernels before 4.8
//! that report a syscall-enter stop after the seccomp stop.

use std::collections::HashSet;
use std::ffi::{CString, OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

use libc::c_char;

use crate::arch::{nr, Regs, LOADER_ADDRESS};
use crate::config::Config;
use crate::ctx::{Ctx, KernelInfo};
use crate::errno::Errno;
use crate::fast::{self, Answer, Fast};
use crate::sys::{self, pt};
use crate::tracee::{Expect, First, Tracee};
use crate::{error, execve, ext, gpu, log, mem, path, seccomp, syscall};

const OPTIONS: u32 = pt::O_TRACESYSGOOD
    | pt::O_TRACEFORK
    | pt::O_TRACEVFORK
    | pt::O_TRACECLONE
    | pt::O_TRACEEXEC
    | pt::O_TRACESECCOMP
    | pt::O_EXITKILL;

/// Runs the guest command; returns the exit status for the tracer to exit with.
pub fn run(mut cfg: Config) -> i32 {
    survive_trapped_syscalls();
    gpu::init(&mut cfg);
    path::init(&mut cfg);
    ext::camera::init(&mut cfg);
    ext::namespaces::sweep(&cfg.tmp_dir);
    path::sweep_sockets(&cfg.tmp_dir);
    ext::link2symlink::init(&cfg);
    let fd_limit = raise_fd_limit();
    let mut ctx = Ctx::new(cfg);
    ctx.kernel = probe_kernel();
    mem::set_process_vm(ctx.kernel.process_vm);

    let (pid, seccomp) = match spawn(&ctx.cfg, fd_limit) {
        Ok(started) => started,
        Err(msg) => {
            error!("{msg}");
            return 1;
        }
    };
    ctx.kernel.seccomp = seccomp;
    if seccomp {
        ctx.fast = Fast::new(&ctx.cfg, &ctx.ext.fake_id0);
    }
    log!(2, "kernel: {:?}", ctx.kernel);
    ctx.first_pid = pid;
    ctx.tracees.insert(pid, Tracee::new(pid));
    ignore_signals();

    let mut sup = Supervisor {
        orphans: HashSet::new(),
        first_stop_pending: true,
        missing: HashSet::new(),
    };
    sup.event_loop(&mut ctx)
}

fn probe_kernel() -> KernelInfo {
    let (major, minor) = sys::kernel_version();
    KernelInfo {
        seccomp_before_ptrace_enter: (major, minor) < (4, 8),
        process_vm: mem::probe_process_vm(),
        seccomp: false,
        host_seccomp: host_seccomp(),
    }
}

/// Whether this process already runs under a seccomp filter (`Seccomp: 2` in its status).
fn host_seccomp() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("Seccomp:").map(|v| v.trim() == "2"))
        })
        .unwrap_or(false)
}

/// The tracer holds a descriptor per SysV shm segment: allow as many as the hard limit does.
/// Returns the limit as it was, which the guest gets back before its first `execve`.
fn raise_fd_limit() -> Option<libc::rlimit> {
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: valid out pointer.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) != 0 {
            return None;
        }
        let orig = lim;
        if lim.rlim_cur < lim.rlim_max {
            lim.rlim_cur = lim.rlim_max;
            libc::setrlimit(libc::RLIMIT_NOFILE, &lim);
        }
        Some(orig)
    }
}

/// Android's policy answers syscalls it doesn't know, such as `renameat2` before Android 11, with
/// SIGSYS, which would kill the tracer: let them fail instead.
fn survive_trapped_syscalls() {
    extern "C" fn fail(_: libc::c_int, _: *mut libc::siginfo_t, context: *mut libc::c_void) {
        let context = context.cast::<libc::ucontext_t>();
        // SAFETY: the kernel passes the registers the syscall returns with.
        unsafe { (*context).uc_mcontext.regs[0] = -i64::from(libc::ENOSYS) as u64 };
    }
    // SAFETY: a zeroed `sigaction` is valid, and the handler only writes to its context.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = fail as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_SIGINFO;
        libc::sigaction(libc::SIGSYS, &action, std::ptr::null_mut());
    }
}

/// The tracer only reacts to its tracees: terminal signals (^C, hangup...) are meant for the
/// guest, which gets them from the terminal itself. Job control and fatal faults keep their
/// default action (`EXITKILL` takes the guest down with the tracer).
fn ignore_signals() {
    for sig in 1..32 {
        if matches!(
            sig,
            libc::SIGCHLD
                | libc::SIGCONT
                | libc::SIGSTOP
                | libc::SIGKILL
                | libc::SIGTSTP
                | libc::SIGTTIN
                | libc::SIGTTOU
                | libc::SIGSEGV
                | libc::SIGBUS
                | libc::SIGILL
                | libc::SIGFPE
                | libc::SIGABRT
                | libc::SIGSYS
                | libc::SIGTRAP
        ) {
            continue;
        }
        // SAFETY: installing SIG_IGN.
        unsafe { libc::signal(sig, libc::SIG_IGN) };
    }
}

/// Everything the forked child needs, built before `fork` so the child doesn't allocate.
struct Launch {
    program: CString,
    argv: Vec<CString>,
    envp: Vec<CString>,
    cwd: CString,
    root: CString,
    filter: Vec<libc::sock_filter>,
    use_seccomp: bool,
    fd_limit: Option<libc::rlimit>,
    error: Vec<u8>,
}

fn cstring(bytes: impl Into<Vec<u8>>) -> Result<CString, String> {
    CString::new(bytes).map_err(|_| "argument contains a NUL byte".to_string())
}

impl Launch {
    fn new(cfg: &Config, fd_limit: Option<libc::rlimit>) -> Result<Launch, String> {
        let program = guest_program(cfg, &cfg.command[0]);
        let argv = cfg
            .command
            .iter()
            .map(|a| cstring(a.as_bytes()))
            .collect::<Result<_, _>>()?;
        let envp = std::env::vars_os()
            .map(|(k, v)| {
                let mut kv = k.into_vec();
                kv.push(b'=');
                kv.extend(v.into_vec());
                cstring(kv)
            })
            .collect::<Result<_, _>>()?;
        let disabled = std::env::var_os("PROOT_NO_SECCOMP").is_some();
        let error =
            format!("proot error: can't execute '{}': errno ", program.display()).into_bytes();
        Ok(Launch {
            program: cstring(program.into_os_string().into_vec())?,
            argv,
            envp,
            cwd: cstring(path::to_host(cfg, &cfg.cwd).into_os_string().into_vec())?,
            root: cstring(cfg.rootfs.as_os_str().as_bytes())?,
            filter: seccomp::program(gpu::is_bound(cfg), ext::camera::is_bound(cfg)),
            use_seccomp: !disabled,
            fd_limit,
            error,
        })
    }
}

/// Guest path of the command: as given when it contains a `/`, else the first match in
/// `$PATH` inside the rootfs (looked up on the host side, which is enough for a start command).
fn guest_program(cfg: &Config, name: &OsStr) -> PathBuf {
    if name.as_bytes().contains(&b'/') {
        return PathBuf::from(name);
    }
    let search = std::env::var_os("PATH").unwrap_or_else(|| {
        OsString::from("/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin")
    });
    std::env::split_paths(&search)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|guest| {
            // Not followed: a symlink's target is a guest path.
            let found = std::fs::symlink_metadata(path::to_host(cfg, guest));
            found.is_ok_and(|it| !it.is_dir())
        })
        .unwrap_or_else(|| PathBuf::from(name))
}

fn pipe() -> Result<[i32; 2], String> {
    let mut fds = [0; 2];
    // SAFETY: valid out array.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(format!("pipe: {}", Errno::last()));
    }
    Ok(fds)
}

/// Forks the first guest process and seizes it. Returns its pid and whether its seccomp filter
/// is in place. The child is left stopped by its own `SIGSTOP`, reported by the event loop.
fn spawn(cfg: &Config, fd_limit: Option<libc::rlimit>) -> Result<(i32, bool), String> {
    let launch = Launch::new(cfg, fd_limit)?;
    let mut argv: Vec<*const c_char> = launch.argv.iter().map(|a| a.as_ptr()).collect();
    argv.push(std::ptr::null());
    let mut envp: Vec<*const c_char> = launch.envp.iter().map(|e| e.as_ptr()).collect();
    envp.push(std::ptr::null());
    let go = pipe()?;
    let status = pipe()?;

    // SAFETY: the child only makes async-signal-safe calls on data prepared above.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err(format!("fork: {}", Errno::last()));
    }
    if pid == 0 {
        // SAFETY: in the child, see above.
        unsafe { child(&launch, &argv, &envp, go[0], status[1]) }
    }
    // SAFETY: closing our copies of the child's pipe ends, then talking over ours.
    unsafe {
        libc::close(go[0]);
        libc::close(status[1]);
        let seized = sys::seize(pid, OPTIONS);
        if let Err(e) = seized {
            libc::kill(pid, libc::SIGKILL);
            return Err(format!("ptrace(SEIZE): {e}"));
        }
        let byte = 1u8;
        libc::write(go[1], &byte as *const u8 as *const _, 1);
        libc::close(go[1]);
        let mut ok = 0u8;
        let n = libc::read(status[0], &mut ok as *mut u8 as *mut _, 1);
        libc::close(status[0]);
        if n != 1 {
            return Err("the guest process died before starting".into());
        }
        Ok((pid, ok == 1))
    }
}

/// The forked child: wait until seized, enter the guest's cwd, install the filter, report,
/// stop, then exec the guest command (which the tracer intercepts).
unsafe fn child(
    l: &Launch,
    argv: &[*const c_char],
    envp: &[*const c_char],
    go: i32,
    status: i32,
) -> ! {
    // Rust ignores SIGPIPE, and an ignored disposition survives execve.
    libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    if let Some(lim) = &l.fd_limit {
        libc::setrlimit(libc::RLIMIT_NOFILE, lim);
    }
    let mut byte = 0u8;
    libc::read(go, &mut byte as *mut u8 as *mut _, 1);
    if libc::chdir(l.cwd.as_ptr()) != 0 {
        libc::chdir(l.root.as_ptr());
    }
    let ok = l.use_seccomp && seccomp::install(&l.filter).is_ok();
    let byte = ok as u8;
    libc::write(status, &byte as *const u8 as *const _, 1);
    libc::kill(libc::getpid(), libc::SIGSTOP);
    libc::execve(l.program.as_ptr(), argv.as_ptr(), envp.as_ptr());
    let errno = Errno::last().0;
    let mut digits = [0u8; 12];
    let mut i = digits.len() - 1;
    digits[i] = b'\n';
    let mut n = errno;
    loop {
        i -= 1;
        digits[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    libc::write(2, l.error.as_ptr() as *const _, l.error.len());
    libc::write(2, digits[i..].as_ptr() as *const _, digits.len() - i);
    libc::_exit(127)
}

/// How to restart a tracee after a stop.
enum Resume {
    /// `PTRACE_SYSCALL` or `PTRACE_CONT` (see [`resume_request`]), delivering this signal.
    Run(i32),
    /// Group-stop: stay stopped but keep reporting events.
    Listen,
}

struct Supervisor {
    /// New children whose first stop came before their parent's fork event: they wait,
    /// stopped, until the event tells who their parent is.
    orphans: HashSet<i32>,
    /// The first guest process's own `SIGSTOP` (see [`child`]) is still to come.
    first_stop_pending: bool,
    /// Syscalls Android's policy trapped so far that PRoot answers with `ENOSYS`.
    missing: HashSet<i64>,
}

fn resume_request(ctx: &Ctx, t: &Tracee) -> u32 {
    if !ctx.kernel.seccomp || t.sys.is_some() || t.starting {
        pt::SYSCALL
    } else {
        pt::CONT
    }
}

fn resume(ctx: &Ctx, t: &Tracee, how: Resume) {
    if let Some(fast) = &ctx.fast {
        fast.publish(ctx, t);
    }
    let r = match how {
        Resume::Run(sig) => sys::resume(resume_request(ctx, t), t.pid, sig),
        Resume::Listen => sys::resume(pt::LISTEN, t.pid, 0),
    };
    if let Err(e) = r {
        log!(2, "[{}] can't resume: {e}", t.pid);
    }
}

/// Writes back what a handler changed: registers, and the syscall number at an enter stop.
/// Failures are only logged: the tracee most likely died, and its exit comes next.
fn write_back(t: &Tracee, before: &Regs, enter: bool) {
    let mut r = Ok(());
    if t.regs != *before {
        r = sys::set_regs(t.pid, &t.regs);
    }
    if let (true, Some(sc)) = (enter, &t.sys) {
        if sc.new_nr != sc.nr && r.is_ok() {
            r = sys::set_syscall_nr(t.pid, sc.new_nr);
        }
    }
    if let Err(e) = r {
        log!(1, "[{}] can't write registers: {e}", t.pid);
    }
}

impl Supervisor {
    fn event_loop(&mut self, ctx: &mut Ctx) -> i32 {
        loop {
            let (pid, status) = match sys::wait_any() {
                Ok(w) => w,
                Err(e) => {
                    if e.0 != libc::ECHILD {
                        error!("waitpid: {e}");
                    }
                    return ctx.first_exit.unwrap_or(1);
                }
            };
            if libc::WIFEXITED(status) || libc::WIFSIGNALED(status) {
                if let Some(code) = self.on_exit(ctx, pid, status) {
                    return code;
                }
                continue;
            }
            if !libc::WIFSTOPPED(status) {
                continue;
            }
            let sig = libc::WSTOPSIG(status);
            let event = (status >> 16) & 0xff;
            let Some(mut t) = ctx.tracees.remove(&pid) else {
                self.on_unknown_stop(pid, event);
                continue;
            };
            let how = self.on_stop(ctx, &mut t, sig, event);
            resume(ctx, &t, how);
            if t.gone {
                ext::on_exit(ctx, &mut t);
            } else {
                ctx.tracees.insert(t.pid, t);
            }
        }
    }

    fn on_exit(&mut self, ctx: &mut Ctx, pid: i32, status: i32) -> Option<i32> {
        if let Some(mut t) = ctx.tracees.remove(&pid) {
            ext::on_exit(ctx, &mut t);
        }
        self.orphans.remove(&pid);
        self.end_lost_children(ctx);
        let code = if libc::WIFEXITED(status) {
            libc::WEXITSTATUS(status)
        } else {
            128 + libc::WTERMSIG(status)
        };
        log!(2, "[{pid}] exited with status {code}");
        if pid != ctx.first_pid {
            return None;
        }
        ctx.first_exit = Some(code);
        for &other in ctx.tracees.keys().chain(self.orphans.iter()) {
            // SAFETY: plain kill(2).
            unsafe { libc::kill(other, libc::SIGKILL) };
        }
        Some(code)
    }

    /// A process that was killed before it could tell about its new child leaves that stopped for
    /// good. It happens when a namespace of process ids ends.
    fn end_lost_children(&self, ctx: &Ctx) {
        for &pid in &self.orphans {
            let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
            let number = |name| {
                let mut lines = status.lines();
                lines.find_map(|it| it.strip_prefix(name)?.trim().parse::<i32>().ok())
            };
            let is_thread = number("Tgid:") != Some(pid);
            if !is_thread && number("PPid:").is_some_and(|it| !ctx.tracees.contains_key(&it)) {
                // SAFETY: plain kill(2).
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        }
    }

    /// A stop from a pid the tracer doesn't know yet: a new child whose parent's fork event
    /// hasn't been seen.
    fn on_unknown_stop(&mut self, pid: i32, event: i32) {
        if event == pt::EVENT_STOP {
            self.orphans.insert(pid);
        } else {
            let _ = sys::resume(pt::CONT, pid, 0);
        }
    }

    fn on_stop(&mut self, ctx: &mut Ctx, t: &mut Tracee, sig: i32, event: i32) -> Resume {
        match event {
            0 if sig == libc::SIGTRAP | 0x80 => self.on_syscall_stop(ctx, t),
            0 if sig == libc::SIGSYS => self.on_sigsys(ctx, t),
            0 if sig == libc::SIGSTOP && self.first_stop_pending && t.pid == ctx.first_pid => {
                self.first_stop_pending = false;
                Resume::Run(0)
            }
            0 => {
                // Or the handler's first syscall would pass for the restarted one.
                if t.expect == Expect::Restarted {
                    let before = t.regs;
                    let sc = t.sys.take();
                    if let Some((regs, _)) = t.redo.take() {
                        t.regs = regs;
                    } else if let Some(mut sc) = sc {
                        ext::sysvipc::interrupted(ctx, t, &mut sc);
                    }
                    t.expect = Expect::Free;
                    write_back(t, &before, false);
                }
                Resume::Run(fast::on_signal(ctx, t, sig).unwrap_or(sig))
            }
            pt::EVENT_SECCOMP => self.on_enter(ctx, t),
            pt::EVENT_FORK | pt::EVENT_VFORK | pt::EVENT_CLONE => self.on_new_child(ctx, t, event),
            pt::EVENT_EXEC => self.on_exec(ctx, t),
            pt::EVENT_STOP
                if matches!(
                    sig,
                    libc::SIGSTOP | libc::SIGTSTP | libc::SIGTTIN | libc::SIGTTOU
                ) =>
            {
                Resume::Listen
            }
            _ => Resume::Run(0),
        }
    }

    /// Fetches the registers into `t.regs`; `false` when the tracee vanished.
    fn fetch(t: &mut Tracee) -> bool {
        match sys::get_regs(t.pid) {
            Ok(regs) => {
                t.regs = regs;
                true
            }
            Err(_) => false,
        }
    }

    /// A seccomp stop, or a syscall-enter stop without seccomp.
    fn on_enter(&mut self, ctx: &mut Ctx, t: &mut Tracee) -> Resume {
        if t.expect == Expect::Restarted {
            t.expect = Expect::SyscallExit;
            return Resume::Run(0);
        }
        if !Self::fetch(t) {
            return Resume::Run(0);
        }
        let before = t.regs;
        // Without seccomp, the loader's own syscalls stop as well.
        if before.pc >> 32 == LOADER_ADDRESS >> 32 {
            return Resume::Run(0);
        }
        match fast::on_syscall(ctx, t) {
            Answer::Yes => return Resume::Run(0),
            Answer::Far(site) if map_page_first(t, site) => {}
            _ => syscall::enter(ctx, t),
        }
        write_back(t, &before, true);
        t.expect = match (
            &t.sys,
            ctx.kernel.seccomp && ctx.kernel.seccomp_before_ptrace_enter,
        ) {
            (None, _) => Expect::Free,
            (Some(_), true) => Expect::SyscallEnterThenExit,
            (Some(_), false) => Expect::SyscallExit,
        };
        // Kernels 4.8+ run seccomp after the enter stop: a host policy that traps syscall -1
        // then raises SIGSYS for the syscall skipped here.
        if !ctx.kernel.seccomp && ctx.kernel.host_seccomp && !ctx.kernel.seccomp_before_ptrace_enter
        {
            t.ignore_next_sigsys = t.sys.as_ref().is_some_and(|sc| sc.skipped());
        }
        Resume::Run(0)
    }

    fn on_syscall_stop(&mut self, ctx: &mut Ctx, t: &mut Tracee) -> Resume {
        if !Self::fetch(t) {
            return Resume::Run(0);
        }
        if !t.regs.syscall_stop_is_exit() {
            if t.expect == Expect::Restarted {
                if !ctx.kernel.seccomp {
                    t.expect = Expect::SyscallExit;
                }
                return Resume::Run(0);
            }
            if t.starting && self.on_start_syscall(t) {
                return Resume::Run(0);
            }
            if ctx.kernel.seccomp {
                // The enter stop that follows a seccomp stop on kernels before 4.8: already
                // handled.
                t.expect = Expect::SyscallExit;
                return Resume::Run(0);
            }
            return self.on_enter(ctx, t);
        }
        t.expect = Expect::Free;
        if t.sys.is_none() || is_refused(t) {
            return Resume::Run(0);
        }
        let before = t.regs;
        if let Some((regs, first)) = t.redo.take() {
            match first {
                First::Handler if before.ret() != 0 => {
                    log!(1, "[{}] can't put the SIGSYS handler back", t.pid);
                    t.ext.android.forget();
                }
                First::Handler => {}
                First::Page(site) => t.sites.borrow_mut().add_page(before.ret() as u64, site),
            }
            t.sys = None;
            t.regs = regs;
        } else {
            syscall::exit(ctx, t);
        }
        write_back(t, &before, false);
        Resume::Run(0)
    }

    /// A new thread, or the child of a fork, starts with every signal blocked. The kernel resets
    /// the handler of a signal it has to force on a thread that blocks it, so one syscall trapped
    /// by Android there would cost the whole process its SIGSYS handler, and Chromium's sandbox
    /// dies without it. Answers such a syscall before Android's policy sees it.
    fn on_start_syscall(&mut self, t: &mut Tracee) -> bool {
        let nr = t.regs.nr();
        if matches!(nr, nr::RT_SIGPROCMASK | nr::RT_SIGACTION | nr::EXECVE) {
            t.starting = false;
        }
        // Skipping it with -1 would be trapped as well, so run something harmless instead.
        if !self.missing.contains(&nr) || sys::set_syscall_nr(t.pid, nr::GETTID).is_err() {
            return false;
        }
        let mut sc = syscall::Syscall::of(t);
        sc.new_nr = nr::GETTID;
        sc.result = Some(Errno::ENOSYS.ret());
        t.sys = Some(sc);
        t.expect = Expect::SyscallExit;
        true
    }

    fn on_sigsys(&mut self, ctx: &mut Ctx, t: &mut Tracee) -> Resume {
        let Ok(info) = sys::get_siginfo(t.pid) else {
            return Resume::Run(libc::SIGSYS);
        };
        if info.si_code != sys::SYS_SECCOMP {
            return Resume::Run(libc::SIGSYS);
        }
        if !Self::fetch(t) {
            return Resume::Run(0);
        }
        let before = t.regs;
        // Android's policy traps without data; a guest's own filter may use it to tag traps.
        if info.si_errno != 0 {
            let refused = refuse_ours(t, sys::siginfo_syscall(&info));
            write_back(t, &before, false);
            return Resume::Run(if refused { 0 } else { libc::SIGSYS });
        }
        if !ctx.kernel.host_seccomp {
            return Resume::Run(libc::SIGSYS);
        }
        // The trapped syscall never ran, so an exit stop may not come.
        if let Some(sc) = t.sys.take() {
            if sc.skipped() {
                t.sys = Some(sc);
                syscall::exit(ctx, t);
            } else {
                t.regs.x[..6].copy_from_slice(&sc.args);
            }
            t.expect = Expect::Free;
        }
        let nr = sys::siginfo_syscall(&info);
        if self.put_handler_back(t, nr) {
            write_back(t, &before, false);
            return Resume::Run(0);
        }
        let suppress =
            std::mem::take(&mut t.ignore_next_sigsys) || ext::android::on_sigsys(ctx, t, nr);
        write_back(t, &before, false);
        if suppress && t.sys.is_none() && t.regs.ret() == Errno::ENOSYS.ret() {
            self.missing.insert(nr);
        }
        Resume::Run(if suppress { 0 } else { libc::SIGSYS })
    }

    /// The thread blocked the SIGSYS it is stopped for, so the kernel took the handler away from its
    /// process. Lets the thread set it again, and then make its syscall once more. That is trapped
    /// again, but not blocked anymore. Until then, a trap in another thread would still be fatal.
    fn put_handler_back(&mut self, t: &mut Tracee, nr: i64) -> bool {
        let Some(action) = ext::android::lost_handler(t) else {
            return false;
        };
        let bytes: Vec<u8> = action.iter().flat_map(|it| it.to_ne_bytes()).collect();
        let mut sc = syscall::Syscall::of(t);
        let Ok(action) = sc.push(t.pid, &bytes) else {
            log!(1, "[{}] no room for the SIGSYS handler", t.pid);
            t.ext.android.forget();
            return false;
        };
        log!(2, "[{}] syscall {nr} took the SIGSYS handler", t.pid);
        t.regs.pc -= 4;
        t.regs.x[8] = nr as u64;
        t.redo = Some((t.regs, First::Handler));
        sc.new_nr = nr::RT_SIGACTION;
        sc.new_args = [libc::SIGSYS as u64, action, 0, 8, 0, 0];
        t.regs.x[8] = sc.new_nr as u64;
        t.regs.x[..6].copy_from_slice(&sc.new_args);
        t.sys = Some(sc);
        t.expect = Expect::Restarted;
        true
    }

    fn on_new_child(&mut self, ctx: &mut Ctx, parent: &mut Tracee, event: i32) -> Resume {
        let Ok(pid) = sys::get_event_msg(parent.pid) else {
            return Resume::Run(0);
        };
        let pid = pid as i32;
        let flags = clone_flags(parent, event);
        let mut child = Tracee::child_of(parent, pid, flags);
        if flags & libc::CLONE_NEWNS as u64 != 0 {
            ctx.unshare_mounts(&mut child);
        }
        child.starting = ctx.kernel.host_seccomp
            && !ctx.kernel.seccomp_before_ptrace_enter
            && sys::blocks_signal(parent.pid, libc::SIGSYS);
        log!(2, "[{}] new child {pid} (flags {flags:#x})", parent.pid);
        if self.orphans.remove(&pid) {
            resume(ctx, &child, Resume::Run(0));
        }
        ctx.tracees.insert(pid, child);
        Resume::Run(0)
    }

    fn on_exec(&mut self, ctx: &mut Ctx, t: &mut Tracee) -> Resume {
        // A non-leader thread that execs takes over the leader's pid.
        if let Ok(old) = sys::get_event_msg(t.pid) {
            let old = old as i32;
            if old != t.pid {
                if let Some(mut execing) = ctx.tracees.remove(&old) {
                    execing.pid = t.pid;
                    execing.tgid = t.pid;
                    *t = execing;
                }
            }
        }
        let tgid = t.tgid;
        let threads: Vec<i32> = ctx
            .tracees
            .values()
            .filter(|o| o.tgid == tgid)
            .map(|o| o.pid)
            .collect();
        for pid in threads {
            if let Some(mut gone) = ctx.tracees.remove(&pid) {
                ext::on_exit(ctx, &mut gone);
            }
        }
        if !Self::fetch(t) {
            return Resume::Run(0);
        }
        let before = t.regs;
        execve::on_exec_event(ctx, t);
        t.ext.android.exec();
        write_back(t, &before, false);
        Resume::Run(0)
    }
}

/// Makes `t`, which stopped at a syscall, map a page for stubs near the `svc` at `site` before that.
fn map_page_first(t: &mut Tracee, site: u64) -> bool {
    let Some(args) = fast::map_page(t.pid, site) else {
        t.sites.borrow_mut().add_page(0, site);
        return false;
    };
    let mut again = t.regs;
    again.pc -= 4;
    let mut sc = syscall::Syscall::of(t);
    (sc.new_nr, sc.new_args) = (nr::MMAP, args);
    t.regs.x[8] = nr::MMAP as u64;
    t.regs.x[..6].copy_from_slice(&args);
    t.redo = Some((again, First::Page(site)));
    t.sys = Some(sc);
    true
}

/// Whether `t`, at the exit stop of what PRoot runs in place of its syscall, didn't run that because
/// of a filter of its own: then there is no result, and [`refuse_ours`] comes next, with the SIGSYS.
fn is_refused(t: &Tracee) -> bool {
    let replaced = t.sys.as_ref().filter(|sc| sc.new_nr != sc.nr);
    replaced
        .is_some_and(|sc| t.sites.borrow().is_off() && sys::pending_trap(t.pid) == Some(sc.new_nr))
}

/// The guest's own filter trapped syscall `nr`. When that isn't what the guest asked for, but what
/// PRoot runs in its place, such as the `openat` of a `shmat`, its handler couldn't make sense of it
/// (Chromium's ends the process): the syscall fails instead. Returns whether it was one of those.
fn refuse_ours(t: &mut Tracee, nr: i64) -> bool {
    let Some(sc) = t.sys.take_if(|sc| sc.nr != nr) else {
        return false;
    };
    log!(
        2,
        "[{}] the guest's filter refuses {nr} for {}",
        t.pid,
        sc.nr
    );
    t.regs.x[1..6].copy_from_slice(&sc.args[1..6]);
    t.regs.x[8] = sc.nr as u64;
    t.expect = Expect::Free;
    t.regs.set_ret(Errno::EACCES.ret());
    true
}

/// The `clone` flags of the syscall that raised a fork/vfork/clone event in `parent`.
fn clone_flags(parent: &mut Tracee, event: i32) -> u64 {
    let fallback = if event == pt::EVENT_VFORK {
        (libc::CLONE_VFORK | libc::CLONE_VM) as u64
    } else {
        0
    };
    let Ok(regs) = sys::get_regs(parent.pid) else {
        return fallback;
    };
    let arg0 = parent.sys.as_ref().map_or(regs.x[0], |sc| sc.args[0]);
    match regs.nr() {
        nr::CLONE => arg0,
        nr::CLONE3 => mem::read_pod::<u64>(parent.pid, arg0).unwrap_or(fallback),
        _ => fallback,
    }
}
