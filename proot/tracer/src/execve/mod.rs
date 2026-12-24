//! `execve` / `execveat`.
//!
//! Android forbids executing files from the app's data directory, so guest programs are never
//! executed directly. Enter: translate the path, resolve `#!` scripts (rewriting argv, up to 5
//! levels like Linux), read the ELF headers of the program and its `PT_INTERP`, build a [`Pending`] load
//! plan, and make the kernel execute the loader (`ctx.cfg.loader`) with the guest's own argv and
//! envp. Exit (success): write the load script below the new `sp` and put its address in x0; the
//! loader maps the program and interpreter, fixes the auxv (`AT_PHDR`, `AT_PHENT`, `AT_PHNUM`,
//! `AT_ENTRY`, `AT_BASE`, `AT_EXECFN`) and jumps to the entry point. Exit (failure): nothing to do.
//!
//! The script names files by guest path: the loader's `openat` is trapped and translated like
//! any other guest syscall.
//!
//! `t.exe` becomes the guest path of the program (what `/proc/<pid>/exe` shows).
//!
//! The path the guest named is recorded in `sc.paths` (index 0, or 1 for `execveat`) for the
//! post-hooks, although the argument register then points at the loader's host path.

use std::ffi::OsStr;
use std::fs::File;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};

use crate::arch::{nr, SCRATCH_ADDRESS, SCRATCH_SLOT, SCRATCH_SLOTS};
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::ext::link2symlink;
use crate::mem;
use crate::path::{self, Follow};
use crate::syscall::{PathArg, Syscall};
use crate::tracee::Tracee;
use crate::{error, log};

pub mod elf;
pub mod loadscript;
pub mod shebang;

/// Nested scripts (a script whose interpreter is a script...): Linux runs 5 levels, then `ELOOP`.
const MAX_SCRIPT_DEPTH: usize = 5;

/// What the kernel lets argv and envp take together (a quarter of the 8 MiB default stack):
/// a script's argv beyond that is `E2BIG`.
const ARG_MAX: usize = 2 << 20;

/// The plan built at enter and consumed at the exit of a successful exec.
#[derive(Clone, Debug, Default)]
pub struct Pending {
    /// Guest path the loader opens to map the program.
    pub program_path: Vec<u8>,
    pub program: elf::Image,
    /// Guest path and layout of the ELF interpreter.
    pub interp: Option<(Vec<u8>, elf::Image)>,
    /// The path as the guest passed it (`AT_EXECFN`, process name).
    pub execfn: Vec<u8>,
    /// Canonical guest path of the program (the interpreter of a script), the new `t.exe`.
    pub exe: PathBuf,
    /// Host path of the program.
    pub host: PathBuf,
}

pub const TRAPPED: &[i64] = &[nr::EXECVE, nr::EXECVEAT];

/// An argv entry: kept where the guest put it, or new (script interpreter, argument, path).
enum Arg {
    Guest(u64),
    New(Vec<u8>),
}

/// Called by [`crate::syscall::translate::enter`] for `execve`/`execveat`.
pub fn enter(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    t.exec = None;
    let at = sc.nr == nr::EXECVEAT;
    let (path_index, argv_index) = if at { (1, 2) } else { (0, 1) };
    let dirfd = if at {
        sc.args[0] as i32
    } else {
        libc::AT_FDCWD
    };
    let flags = if at { sc.args[4] as i32 } else { 0 };
    if flags & !(libc::AT_EMPTY_PATH | libc::AT_SYMLINK_NOFOLLOW) != 0 {
        return Err(Errno::EINVAL);
    }

    let raw = mem::read_cstr(t.pid, sc.args[path_index], libc::PATH_MAX as usize)?;
    let (mut guest, mut host) = resolve(ctx, t, dirfd, &raw, flags)?;
    sc.paths.push(PathArg {
        index: path_index,
        dirfd,
        guest_raw: PathBuf::from(OsStr::from_bytes(&raw)),
        guest: guest.clone(),
        host: host.clone(),
    });
    let execfn = execfn(dirfd, &raw);

    // Scripts: argv becomes interpreter, optional argument, script path as given, argv[1..].
    let mut argv: Option<Vec<Arg>> = None;
    let mut given = execfn.clone();
    let mut depth = 0;
    let (file, head) = loop {
        let (file, head) = open_exec(&host)?;
        if !shebang::is_script(&head) {
            break (file, head);
        }
        if depth == MAX_SCRIPT_DEPTH {
            return Err(Errno::ELOOP);
        }
        depth += 1;
        let script = shebang::parse(&head)?;
        let old = match argv.take() {
            Some(v) => v,
            None => read_argv(t.pid, sc.args[argv_index])?,
        };
        let mut new = vec![Arg::New(script.interp.clone())];
        new.extend(script.arg.map(Arg::New));
        new.push(Arg::New(std::mem::replace(&mut given, script.interp)));
        new.extend(old.into_iter().skip(1));
        argv = Some(new);
        (guest, host) = path::translate(
            ctx,
            t,
            libc::AT_FDCWD,
            Path::new(OsStr::from_bytes(&given)),
            Follow::Yes,
        )?;
    };

    if !elf::is_elf(&head) {
        return Err(Errno::ENOEXEC);
    }
    let program = elf::load(&file, &head, elf::EXEC_PIC_ADDRESS)?;
    let interp = match &program.interp {
        Some(p) => Some(load_interp(ctx, t, p)?),
        None => None,
    };

    if let Some(argv) = argv {
        let addr = push_argv(sc, t.pid, &argv)?;
        sc.set_arg(argv_index, addr);
    }
    let loader = sc.push_cstr(t.pid, ctx.cfg.loader.as_os_str().as_bytes())?;
    sc.set_arg(path_index, loader);
    if at {
        sc.set_arg(0, libc::AT_FDCWD as i64 as u64);
        sc.set_arg(4, 0);
    }
    sc.need_exit = true;

    log!(2, "[{}] execve {}", t.pid, guest.display());
    t.exec = Some(Pending {
        program_path: guest.as_os_str().as_bytes().to_vec(),
        program,
        interp,
        execfn,
        exe: guest,
        host,
    });
    Ok(())
}

/// Called by [`crate::syscall::translate::exit`] for `execve`/`execveat`.
pub fn exit(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) {
    let _ = (ctx, sc);
    let Some(p) = t.exec.take() else { return };
    if t.regs.ret() < 0 {
        return;
    }
    t.exe = p.exe.clone();
    if let Err(e) = start_loader(t, &p) {
        // The old image is gone: without a script the loader can't run the program.
        error!("[{}] can't hand the load script to the loader: {e}", t.pid);
        // SAFETY: plain kill(2) on a tracee we own.
        unsafe { libc::kill(t.pid, libc::SIGKILL) };
    }
}

/// Called by the supervisor at `PTRACE_EVENT_EXEC` (before the exit stop). The old process
/// image is gone: thread tracees of the same tgid other than `t` no longer exist.
pub fn on_exec_event(ctx: &mut Ctx, t: &mut Tracee) {
    let _ = ctx;
    if let Some(p) = &t.exec {
        t.exe = p.exe.clone();
    }
}

/// Canonical guest path and host path of the file `execve`/`execveat` names.
fn resolve(
    ctx: &Ctx,
    t: &Tracee,
    dirfd: i32,
    raw: &[u8],
    flags: i32,
) -> Result<(PathBuf, PathBuf)> {
    if raw.is_empty() {
        if flags & libc::AT_EMPTY_PATH == 0 {
            return Err(Errno::ENOENT);
        }
        return fd_path(ctx, t, dirfd);
    }
    let follow = if flags & libc::AT_SYMLINK_NOFOLLOW != 0 {
        Follow::No
    } else {
        Follow::Yes
    };
    let (guest, host) = path::translate(ctx, t, dirfd, Path::new(OsStr::from_bytes(raw)), follow)?;
    if follow == Follow::No
        && std::fs::symlink_metadata(&host).is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err(Errno::ELOOP);
    }
    Ok((guest, host))
}

/// The file open as `fd` in `t` (`execveat` with `AT_EMPTY_PATH`). Files that have no guest
/// path (memfd, deleted files) can't be opened by the loader: `ENOSYS`, on which glibc's
/// `fexecve` runs `/proc/self/fd/N` instead, like with PRoot.
fn fd_path(ctx: &Ctx, t: &Tracee, fd: i32) -> Result<(PathBuf, PathBuf)> {
    if fd == libc::AT_FDCWD {
        let guest = path::guest_cwd(ctx, t)?;
        let host = path::to_host(ctx.cfg_of(t), &guest);
        return Ok((guest, host));
    }
    let host =
        std::fs::read_link(format!("/proc/{}/fd/{}", t.pid, fd)).map_err(|_| Errno::EBADF)?;
    if !host.is_absolute() || !host.exists() {
        return Err(Errno::ENOSYS);
    }
    let guest = link2symlink::opened_name(ctx, t, &host)
        .or_else(|| path::to_guest(ctx.cfg_of(t), &host))
        .ok_or(Errno::ENOSYS)?;
    Ok((guest, host))
}

/// `AT_EXECFN` and the process name: the path as given, or `/dev/fd/N[/path]` like Linux for
/// `execveat` relative to a descriptor.
fn execfn(dirfd: i32, raw: &[u8]) -> Vec<u8> {
    if dirfd == libc::AT_FDCWD || raw.first() == Some(&b'/') {
        return raw.to_vec();
    }
    let mut s = format!("/dev/fd/{dirfd}").into_bytes();
    if !raw.is_empty() {
        s.push(b'/');
        s.extend_from_slice(raw);
    }
    s
}

/// Opens a file the kernel would agree to execute and reads its first bytes.
fn open_exec(host: &Path) -> Result<(File, Vec<u8>)> {
    let meta = std::fs::metadata(host)?;
    if !meta.is_file() || meta.mode() & 0o111 == 0 || noexec_mount(host) {
        return Err(Errno::EACCES);
    }
    let file = File::open(host)?;
    let mut head = vec![0u8; shebang::BUF_SIZE];
    let n = file.read_at(&mut head, 0)?;
    head.truncate(n);
    Ok((file, head))
}

fn noexec_mount(host: &Path) -> bool {
    let Ok(c) = std::ffi::CString::new(host.as_os_str().as_bytes()) else {
        return false;
    };
    let mut st = unsafe { std::mem::zeroed::<libc::statvfs>() };
    unsafe { libc::statvfs(c.as_ptr(), &mut st) == 0 && st.f_flag & libc::ST_NOEXEC != 0 }
}

fn load_interp(ctx: &Ctx, t: &Tracee, interp: &[u8]) -> Result<(Vec<u8>, elf::Image)> {
    let (guest, host) = path::translate(
        ctx,
        t,
        libc::AT_FDCWD,
        Path::new(OsStr::from_bytes(interp)),
        Follow::Yes,
    )?;
    let (file, head) = open_exec(&host)?;
    // Linux: an interpreter that isn't an arm64 ELF is "accessing a corrupted shared library".
    let image = elf::load(&file, &head, elf::INTERP_PIC_ADDRESS).map_err(|e| {
        if e == Errno::ENOEXEC {
            Errno(libc::ELIBBAD)
        } else {
            e
        }
    })?;
    Ok((guest.as_os_str().as_bytes().to_vec(), image))
}

fn read_argv(pid: i32, addr: u64) -> Result<Vec<Arg>> {
    if addr == 0 {
        return Ok(Vec::new());
    }
    Ok(mem::read_ptr_array(pid, addr, ARG_MAX / 8)?
        .into_iter()
        .map(Arg::Guest)
        .collect())
}

/// Pushes the new strings and the NULL-terminated pointer array; returns the array's address.
fn push_argv(sc: &mut Syscall, pid: i32, argv: &[Arg]) -> Result<u64> {
    let mut blob = Vec::new();
    for arg in argv {
        if let Arg::New(s) = arg {
            blob.extend_from_slice(s);
            blob.push(0);
        }
    }
    let base = sc.push(pid, &blob).map_err(|_| Errno(libc::E2BIG))?;
    let mut offset = 0;
    let mut ptrs = Vec::with_capacity((argv.len() + 1) * 8);
    for arg in argv {
        let ptr = match arg {
            Arg::Guest(p) => *p,
            Arg::New(s) => {
                let p = base + offset;
                offset += s.len() as u64 + 1;
                p
            }
        };
        ptrs.extend_from_slice(&ptr.to_le_bytes());
    }
    ptrs.extend_from_slice(&0u64.to_le_bytes());
    sc.push(pid, &ptrs).map_err(|_| Errno(libc::E2BIG))
}

/// Writes the load script and its strings below the new stack pointer and points sp and x0 at
/// it. The loader runs on the stack below the script.
fn start_loader(t: &mut Tracee, p: &Pending) -> Result<()> {
    let sp = t.regs.sp;
    let mut strings = Vec::new();
    let mut add_string = |s: &[u8]| {
        let offset = strings.len() as u64;
        strings.extend_from_slice(s);
        strings.push(0);
        offset
    };
    let program_path = add_string(&p.program_path);
    let interp_path = p.interp.as_ref().map(|(path, _)| add_string(path));
    let execfn = add_string(&p.execfn);

    let script_words = script_len(p);
    let total = script_words as u64 * 8 + strings.len() as u64;
    let base = (sp - total) & !15;
    let strings_at = base + script_words as u64 * 8;

    let mut words = Vec::with_capacity(script_words);
    // First, because the loader's own `openat` needs it.
    words.extend(
        loadscript::Mmap {
            action: loadscript::MMAP_ANON,
            addr: SCRATCH_ADDRESS,
            length: SCRATCH_SLOT * SCRATCH_SLOTS,
            prot: (libc::PROT_READ | libc::PROT_WRITE) as u64,
            ..Default::default()
        }
        .encode(),
    );
    open_and_map(&mut words, strings_at + program_path, &p.program);
    if let (Some((_, interp)), Some(path)) = (&p.interp, interp_path) {
        open_and_map(&mut words, strings_at + path, interp);
    }
    if needs_exec_stack(p) {
        let start = sp & !(elf::page_size() - 1);
        words.extend(
            loadscript::StackExec {
                action: loadscript::STACK_EXEC,
                start,
            }
            .encode(),
        );
    }
    let entry = p.interp.as_ref().map_or(p.program.entry, |(_, i)| i.entry);
    let start = loadscript::Start {
        action: loadscript::START,
        stack_pointer: sp,
        entry_point: entry,
        at_phdr: p.program.phdr,
        at_phent: 56,
        at_phnum: p.program.phnum,
        at_entry: p.program.entry,
        at_base: p.interp.as_ref().map_or(0, |(_, i)| i.bias),
        execfn: strings_at + execfn,
    };
    words.extend(start.encode());
    debug_assert_eq!(words.len(), script_words);

    let mut bytes = Vec::with_capacity(total as usize);
    for w in &words {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    bytes.extend_from_slice(&strings);
    mem::write(t.pid, base, &bytes)?;
    t.regs.sp = base;
    t.regs.x[0] = base;
    Ok(())
}

fn script_len(p: &Pending) -> usize {
    use loadscript::{words, Mmap, Open, StackExec, Start};
    let image = |i: &elf::Image| words::<Open>() + i.mappings.len() * words::<Mmap>();
    words::<Mmap>()
        + image(&p.program)
        + p.interp.as_ref().map_or(0, |(_, i)| image(i))
        + if needs_exec_stack(p) {
            words::<StackExec>()
        } else {
            0
        }
        + words::<Start>()
}

fn needs_exec_stack(p: &Pending) -> bool {
    p.program.exec_stack || p.interp.as_ref().is_some_and(|(_, i)| i.exec_stack)
}

fn open_and_map(words: &mut Vec<u64>, path: u64, image: &elf::Image) {
    words.extend(
        loadscript::Open {
            action: loadscript::OPEN,
            path,
        }
        .encode(),
    );
    for m in &image.mappings {
        let action = if m.anon {
            loadscript::MMAP_ANON
        } else {
            loadscript::MMAP_FILE
        };
        let stmt = loadscript::Mmap {
            action,
            addr: m.addr,
            length: m.length,
            prot: m.prot,
            offset: m.offset,
            clear_length: m.clear,
        };
        words.extend(stmt.encode());
    }
}
