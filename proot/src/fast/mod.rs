//! Lets guest processes look up files by themselves, which is far cheaper than a stop at the tracer
//! (some microseconds instead of hundreds on a phone).
//!
//! The first time one of [`shared::NUMBERS`] stops at the tracer, the `svc` instruction it came from
//! is replaced with a branch to a stub nearby. The stub calls [`inside`], which the loader brings into
//! every process. It either answers the syscall, or the stub makes it after all, and it stops at the
//! tracer as before:
//!
//! ```text
//! str x30, [sp, #-32]!
//! stp x16, x17, [sp, #16]
//! ldr x16, entry
//! blr x16                    // restores x16 and x17
//! ldr x30, [sp], #32         // not answered
//! svc #0
//! b   behind the old svc
//! ldr x30, [sp], #32         // answered
//! b   behind the old svc
//! ```
//!
//! Only a direct branch will do: a signal, which seccomp could send as well, stops at the tracer
//! like a syscall. What `inside` itself asks the kernel for comes from the loader's addresses, which
//! the seccomp filter lets through. It finds all it needs to know in [`Shared`].

pub mod shared;

use std::fs::File;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::ptr;

use crate::arch::{Regs, LOADER_ADDRESS, SCRATCH_ADDRESS, SCRATCH_SLOT, SCRATCH_SLOTS};
use crate::config::Config;
use crate::ctx::Ctx;
use crate::errno::Result;
use crate::ext::fake_id0;
use crate::tracee::Tracee;
use crate::{gpu, mem, sys};
use shared::{Here, Shared, Thread, AREA, AREAS_ADDRESS, GROUPS, HERE_ADDRESS, THREADS};

const _: () = assert!(HERE_ADDRESS == SCRATCH_ADDRESS + SCRATCH_SLOT * SCRATCH_SLOTS);

const SVC: u32 = 0xd400_0001;
/// How far a branch reaches.
const REACH: u64 = 1 << 27;
/// Instructions of a stub, and where its `svc` is.
const STUB: usize = 9;
const STUB_SVC: u64 = 5 * 4;

/// [`Shared`], as the tracer sees it.
pub struct Fast {
    shared: *mut Shared,
    file: OwnedFd,
}

impl Fast {
    /// `None` where it can't work: then everything stops at the tracer.
    pub fn new(cfg: &Config, ids: &fake_id0::Global) -> Option<Fast> {
        let file = sys::unlinked_file(&cfg.tmp_dir).ok()?;
        let len = size_of::<Shared>();
        File::from(file.try_clone().ok()?)
            .set_len(len as u64)
            .ok()?;
        // SAFETY: a new mapping of a file of that size, which reads as zeros. Guest processes only
        // read it, and only `signals` of a thread that runs.
        let shared = unsafe {
            let access = libc::PROT_READ | libc::PROT_WRITE;
            libc::mmap(
                ptr::null_mut(),
                len,
                access,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if shared == libc::MAP_FAILED {
            return None;
        }
        let fast = Fast {
            shared: shared.cast(),
            file,
        };
        // SAFETY: zeros are a valid `Shared`, and nobody else has it yet.
        let shared = unsafe { &mut *fast.shared };
        shared.real_uid = ids.real_uid;
        shared.real_gid = ids.real_gid;
        shared.statx = sys::has_statx();
        shared.gpu = gpu::is_bound(cfg);
        let chip = std::env::var("PROOT_GPU_CHIP").ok();
        shared.gpu_chip = chip.and_then(|it| it.parse().ok()).unwrap_or(0);
        let mut binds = Vec::new();
        for bind in &cfg.binds {
            binds.extend_from_slice(bind.guest.as_os_str().as_bytes());
            binds.push(0);
        }
        let rootfs = cfg.rootfs.as_os_str().as_bytes();
        let fits = shared.rootfs.set(rootfs)
            && shared
                .tmp_dir
                .set(cfg.tmp_dir.canonicalize().ok()?.as_os_str().as_bytes())
            && shared.binds.set(&binds);
        let root = |path: &[u8]| path == b"/";
        (fits && !root(rootfs) && !shared.binds().any(root)).then_some(fast)
    }

    /// Host path of the file for the loader.
    pub fn path(&self) -> String {
        format!("/proc/{}/fd/{}", std::process::id(), self.file.as_raw_fd())
    }

    /// Tells `t`, which is stopped, what is known about it.
    pub fn publish(&self, ctx: &Ctx, t: &Tracee) {
        // SAFETY: the index is in the array, and `t` doesn't read it now.
        let thread = unsafe { &mut (*self.shared).threads[t.pid as usize % THREADS] };
        if thread.tid != t.pid as u32 && ctx.tracees.contains_key(&(thread.tid as i32)) {
            return;
        }
        let cred = &t.ext.fake_id0.cred;
        let mut groups = [0; GROUPS];
        for (to, from) in groups.iter_mut().zip(&cred.groups) {
            *to = *from;
        }
        *thread = Thread {
            tid: t.pid as u32,
            signals: u32::from(!t.held.is_empty()),
            uid: cred.uid,
            gid: cred.gid,
            pid: t.ext.namespaces.pid(t.tgid) as u32,
            group_count: cred.groups.len() as u32,
            groups,
        };
    }
}

/// The branches put into the memory of a process.
#[derive(Clone, Default)]
pub struct Sites {
    /// Pages for stubs, and how many each has.
    pages: Vec<(u64, u64)>,
    /// `svc` instructions with their stub, 0 if there can't be one, and whether they stay when the
    /// rest is turned off.
    sites: Vec<(u64, u64, bool)>,
    /// [`Here::entry`], once it was needed.
    entry: Option<u64>,
    /// Only for what has nothing to do with paths: memory and the GPU.
    off: bool,
}

impl Sites {
    /// For a new program whose loader maps empty pages for stubs at `pages`.
    pub fn new(pages: impl Iterator<Item = u64>, before: &Sites) -> Sites {
        Sites {
            pages: pages.map(|page| (page, 0)).collect(),
            off: before.off,
            ..Default::default()
        }
    }

    /// The `svc` instruction that the one at `pc`, in a stub, stands for.
    fn of_svc(&self, pc: u64) -> Option<u64> {
        let site = self.sites.iter().find(|(_, stub, _)| stub + STUB_SVC == pc);
        site.map(|&(site, ..)| site)
    }

    /// Whether it worked.
    fn add(&mut self, pid: i32, site: u64, stays: bool) -> Result<bool> {
        let entry = match self.entry {
            Some(entry) => entry,
            None => {
                let here: Here = mem::read_pod(pid, HERE_ADDRESS)?;
                self.pages.push((here.stubs, 0));
                *self.entry.insert(here.entry)
            }
        };
        if entry == 0 || mem::read_pod::<u32>(pid, site)? != SVC {
            return Ok(false);
        }
        self.sites.push((site, 0, stays));
        // An address, then the stubs.
        let room = (crate::execve::elf::page_size() - 8) / (STUB as u64 * 4);
        let near = |page: u64| page.abs_diff(site) < REACH - AREA;
        let page = self
            .pages
            .iter_mut()
            .find(|(page, used)| near(*page) && *used < room);
        let Some((page, used)) = page else {
            return Ok(false);
        };
        if *used == 0 {
            mem::write_pod(pid, *page, &entry)?;
        }
        let stub = *page + 8 + *used * STUB as u64 * 4;
        *used += 1;
        let literal = (page.wrapping_sub(stub + 8) >> 2) as u32 & 0x7_ffff;
        let code: [u32; STUB] = [
            0xf81e_0ffe,
            0xa901_47f0,
            0x5800_0010 | literal << 5,
            0xd63f_0200,
            0xf842_07fe,
            SVC,
            branch(stub + 24, site + 4),
            0xf842_07fe,
            branch(stub + 32, site + 4),
        ];
        mem::write_pod(pid, stub, &code)?;
        // A branch may replace an `svc` while other threads run it (Arm ARM, B2.2.5).
        mem::write_pod(pid, site, &branch(site, stub))?;
        self.sites.last_mut().expect("just added").1 = stub;
        Ok(true)
    }

    /// Undoes what may not stay in process `pid`, for good.
    fn remove(&mut self, pid: i32) {
        self.off = true;
        self.sites.retain(|&(site, stub, stays)| {
            // Something else may be there by now.
            if !stays && mem::read_pod(pid, site) == Ok(branch(site, stub)) {
                let _ = mem::write_pod(pid, site, &SVC);
            }
            stays
        });
    }
}

/// The instruction at `from` that goes on at `to`.
fn branch(from: u64, to: u64) -> u32 {
    0x1400_0000 | (to.wrapping_sub(from) >> 2) as u32 & 0x3ff_ffff
}

/// Whether `t`, which stopped at a syscall, makes it again without a stop.
pub fn on_syscall(ctx: &Ctx, t: &mut Tracee) -> bool {
    let nr = t.regs.nr() as u32;
    if ctx.fast.is_none() || !shared::NUMBERS.contains(&nr) {
        return false;
    }
    // Those only stop for such, and an `ioctl` of this kind.
    let stays = matches!(nr, 222 | 226) || nr == 29 && t.regs.x[1] >> 8 & 0xff == u64::from(b'd');
    let site = t.regs.pc - 4;
    let mut sites = t.sites.borrow_mut();
    let known = sites.sites.iter().find(|it| it.0 == site).copied();
    let there = match known {
        // Another thread that stopped here at the same time was first.
        Some((_, stub, _)) => mem::read_pod(t.pid, site) == Ok(branch(site, stub)),
        None if sites.of_svc(site).is_some() || sites.off && !stays => false,
        // The memory may not let us: then it stays as it is.
        None => sites.add(t.pid, site, stays) == Ok(true),
    };
    if !there || sys::set_syscall_nr(t.pid, -1).is_err() {
        return false;
    }
    t.regs.pc = site;
    sys::set_regs(t.pid, &t.regs).is_ok()
}

/// Paths mean something else for `t` from now on, or a filter of its own may not like what
/// [`inside`] asks for.
pub fn turn_off(t: &Tracee) {
    t.sites.borrow_mut().remove(t.pid);
}

/// The signal to deliver instead of `sig`, which `t` stopped for, when it interrupted [`inside`].
pub fn on_signal(ctx: &Ctx, t: &mut Tracee, sig: i32) -> Option<i32> {
    ctx.fast.as_ref()?;
    t.regs = sys::get_regs(t.pid).ok()?;
    let Regs { pc, sp, .. } = t.regs;
    if pc >> 32 != LOADER_ADDRESS >> 32 {
        // Cancelling a thread (32 in glibc, 33 in musl) depends on where it is, and is done with
        // `SA_RESTART`: it is where it made its syscall.
        if sig == 32 || sig == 33 {
            t.regs.pc = t.sites.borrow().of_svc(pc)?;
            sys::set_regs(t.pid, &t.regs).ok()?;
        }
        return None;
    }
    let info = sys::get_siginfo(t.pid).ok()?;
    let working = (AREAS_ADDRESS..AREAS_ADDRESS + THREADS as u64 * AREA).contains(&(sp - 1));
    let fault = info.si_code > 0 && matches!(sig, libc::SIGSEGV | libc::SIGBUS | libc::SIGTRAP);
    if !fault {
        if !working && t.held.is_empty() {
            return None;
        }
        // Like the kernel, or a fast timer adds more than we can deliver.
        if sig >= 32 || t.held.iter().all(|it| it.si_signo != sig) {
            t.held.push(info);
        }
        return Some(0);
    }
    if working {
        // `copy_path` returns -1.
        t.regs.set_ret(-1);
        t.regs.pc = t.regs.x[30];
        sys::set_regs(t.pid, &t.regs).ok()?;
        return Some(0);
    }
    if sig != libc::SIGTRAP {
        return None;
    }
    // At the `brk`, with nothing in the way: one after the other. A handler that looks up files may
    // have got the others already.
    let next = (!t.held.is_empty()).then(|| t.held.remove(0));
    if t.held.is_empty() {
        t.regs.pc += 4;
        sys::set_regs(t.pid, &t.regs).ok()?;
    }
    let Some(info) = next else {
        return Some(0);
    };
    sys::set_siginfo(t.pid, &info).ok()?;
    Some(info.si_signo)
}
