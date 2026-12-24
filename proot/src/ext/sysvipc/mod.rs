//! System V IPC (shm, sem, msg) emulated in the tracer: Android kernels have none. Segments are memfd/ashmem files the tracer maps into the guest by injecting `mmap`.
//!
//! Objects live in [`Global`]; ids are `(slot + 1) | generation << 12` like PRoot's. Nothing
//! here lets the real syscall run:
//! - Most calls are answered at enter and skipped.
//! - Blocking `semop`/`semtimedop`/`msgrcv` turn into `ppoll(NULL, 0, timeout)`, which sleeps
//!   until [`wake`] interrupts it (`PTRACE_INTERRUPT`) or it times out; the exit stop then
//!   reports the result, or rewinds the guest to run the call again.
//! - `shmat` is a chain the guest runs one step at a time: `openat` of the tracer's memfd
//!   through `/proc/<tracer>/fd/N`, then `mmap`, then `close`. After each step the exit stop
//!   rewinds `pc` onto the `svc` with `shmat`'s own number and arguments, so the next step
//!   arrives as a new trapped `shmat` and [`PerTracee`] says which step it is.
//!
//! Wiring the supervisor must provide: [`on_exit`] when a tracee is gone (releases SEM_UNDO
//! adjustments and shm attachments of a finished process), and resuming a
//! `PTRACE_EVENT_STOP` whose signal is `SIGTRAP` (a `PTRACE_INTERRUPT` that came after the
//! syscall it was meant for) with plain `PTRACE_CONT`/`PTRACE_SYSCALL` as for any stop.

mod msg;
mod procfs;
mod sem;
mod shm;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::arch::nr;
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

const IPC_PRIVATE: i32 = 0;
const IPC_CREAT: i32 = 0o1000;
const IPC_EXCL: i32 = 0o2000;
const IPC_NOWAIT: i32 = 0o4000;
const IPC_RMID: i32 = 0;
const IPC_SET: i32 = 1;
const IPC_STAT: i32 = 2;
const IPC_INFO: i32 = 3;
/// glibc's `__IPC_64`, set in `*ctl` commands on some ABIs.
const IPC_64: i32 = 0x100;
/// Most objects of one kind: the slot must fit in the 12 low bits of an id.
const MAX_IDS: usize = 0xFFF;
/// `sizeof(struct ipc64_perm)` on arm64.
const PERM_SIZE: usize = 48;
/// A wait with no timeout still passes a `timespec` so [`wake`] can zero it.
const FOREVER_SECS: i64 = 0x7fff_ffff;

/// Guest-wide IPC objects and the tracees blocked on them.
#[derive(Default)]
pub struct Global {
    shm: Table<shm::Segment>,
    sem: Table<sem::Set>,
    msg: Table<msg::Queue>,
    waiters: Vec<Waiter>,
    /// Whether `memfd_create` works in the tracer, probed on first use.
    memfd: Option<bool>,
}

#[derive(Default, Clone, Debug)]
pub struct PerTracee {
    /// Shared by the threads of a process.
    process: Rc<RefCell<Process>>,
    /// The `shmat` chain in progress.
    shmat: Option<shm::Chain>,
}

impl PerTracee {
    pub fn child(&self, clone_flags: u64) -> PerTracee {
        let process = if clone_flags & libc::CLONE_THREAD as u64 != 0 {
            self.process.clone()
        } else {
            let maps = self.process.borrow().maps.clone();
            Rc::new(RefCell::new(Process {
                maps,
                undo: Vec::new(),
            }))
        };
        PerTracee {
            process,
            shmat: None,
        }
    }
}

/// State of a process (thread group).
#[derive(Default, Debug)]
struct Process {
    /// Attached shm segments. A forked child inherits them; `execve` drops them.
    maps: Vec<shm::Attach>,
    /// `SEM_UNDO` adjustments applied when the process exits.
    undo: Vec<sem::Undo>,
}

#[derive(Default, Clone, Debug)]
pub struct PerSyscall {
    stage: Stage,
    /// The `shmat` step that opens the segment, whose memfd is this tracer fd.
    open_fd: Option<i32>,
    /// A `/proc/sysvipc` snapshot the guest opens instead of the host's table.
    snapshot: Option<PathBuf>,
}

/// What the exit stop of a syscall this module rewrote has to do.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    #[default]
    None,
    /// Replaced by another syscall whose result the guest gets as is.
    Replaced,
    /// Waiting in `ppoll`.
    Wait,
    /// One step of `shmat`.
    Shmat,
}

pub const TRAPPED: &[i64] = &[
    nr::MSGGET,
    nr::MSGCTL,
    nr::MSGRCV,
    nr::MSGSND,
    nr::SEMGET,
    nr::SEMCTL,
    nr::SEMTIMEDOP,
    nr::SEMOP,
    nr::SHMGET,
    nr::SHMCTL,
    nr::SHMAT,
    nr::SHMDT,
];

/// The answer of a handler: `Some(result)` skips the syscall, `None` means the handler
/// replaced it with another one.
type Answer = Result<Option<i64>>;

pub fn enter(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    if !TRAPPED.contains(&sc.nr) {
        return Ok(());
    }
    forget_dead_waiters(ctx, t);
    let answer = match sc.nr {
        nr::MSGGET => msg::get(ctx, t, sc),
        nr::MSGSND => msg::send(ctx, t, sc),
        nr::MSGRCV => msg::receive(ctx, t, sc),
        nr::MSGCTL => msg::control(ctx, t, sc),
        nr::SEMGET => sem::get(ctx, t, sc),
        nr::SEMOP | nr::SEMTIMEDOP => sem::op(ctx, t, sc),
        nr::SEMCTL => sem::control(ctx, t, sc),
        nr::SHMGET => shm::get(ctx, t, sc),
        nr::SHMAT => shm::attach(ctx, t, sc),
        nr::SHMDT => shm::detach(ctx, t, sc),
        _ => shm::control(ctx, t, sc),
    }?;
    if let Some(r) = answer {
        sc.skip(r);
    }
    Ok(())
}

/// After path translation, which would treat a path pushed at enter as a guest path.
pub fn enter_post(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    match sc.ext.sysvipc.open_fd.take() {
        Some(fd) => shm::open_backing(t, sc, fd),
        None => procfs::enter_post(ctx, t, sc),
    }
}

pub fn exit(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) {
    procfs::exit(sc);
    match sc.ext.sysvipc.stage {
        Stage::None => {
            // After a successful exec x0 holds the loader's script address, not 0.
            if matches!(sc.nr, nr::EXECVE | nr::EXECVEAT) && t.regs.ret() >= 0 {
                t.ext.sysvipc.process.borrow_mut().maps.clear();
                ctx.ext.sysvipc.waiters.retain(|w| w.pid != t.pid);
                shm::reap(ctx, t);
            }
            return;
        }
        Stage::Replaced => {}
        Stage::Wait => wait_done(ctx, t, sc),
        Stage::Shmat => shm::attach_step_done(ctx, t, sc),
    }
    // The guest's libc keeps the number in x8 across `svc`; enter replaced it.
    t.regs.x[8] = sc.nr as u64;
}

/// A syscall that won't reach its exit stop: drops what its enter left behind.
pub fn cancel(sc: &mut Syscall) {
    procfs::exit(sc);
}

/// Cleans up after tracers that were killed, and after this one with `own`.
pub fn sweep(tmp_dir: &std::path::Path, own: bool) {
    procfs::sweep(tmp_dir, own);
}

/// To be called by the supervisor when `t` is gone (exited or killed), before it is dropped.
pub fn on_exit(ctx: &mut Ctx, t: &mut Tracee) {
    if let Some(sc) = &mut t.sys {
        cancel(sc);
    }
    ctx.ext.sysvipc.waiters.retain(|w| w.pid != t.pid);
    let process = &t.ext.sysvipc.process;
    if Rc::strong_count(process) == 1 {
        let undo = {
            let mut p = process.borrow_mut();
            p.maps.clear();
            std::mem::take(&mut p.undo)
        };
        sem::apply_undo(ctx, undo);
    }
    shm::reap(ctx, t);
}

/// A tracee blocked in `ppoll` on an object.
#[derive(Debug)]
struct Waiter {
    pid: i32,
    obj: ObjRef,
    kind: WaitKind,
    /// Set by [`wake`]; read by the waiter's exit stop.
    woken: Option<Wake>,
    /// Guest address of the `timespec` its `ppoll` was given.
    timeout: u64,
}

#[derive(Debug)]
enum WaitKind {
    /// `semop` waiting for these operations to become possible.
    Sem(Vec<sem::Sembuf>),
    /// `msgrcv` waiting for a message.
    Msg,
}

#[derive(Clone, Copy, Debug)]
enum Wake {
    /// The guest's syscall returns this.
    Result(i64),
    /// The guest's syscall runs again.
    Restart,
}

/// Turns the syscall into a `ppoll` that sleeps until [`wake`] or `timeout` (`[sec, nsec]`).
fn block(
    ctx: &mut Ctx,
    t: &Tracee,
    sc: &mut Syscall,
    obj: ObjRef,
    kind: WaitKind,
    timeout: Option<[i64; 2]>,
) -> Answer {
    let [sec, nsec] = timeout.unwrap_or([FOREVER_SECS, 0]);
    let mut ts = [0u8; 16];
    ts[..8].copy_from_slice(&sec.to_le_bytes());
    ts[8..].copy_from_slice(&nsec.to_le_bytes());
    let addr = sc.push(t.pid, &ts)?;
    sc.new_nr = nr::PPOLL;
    sc.new_args = [0, 0, addr, 0, 8, 0];
    sc.need_exit = true;
    sc.ext.sysvipc.stage = Stage::Wait;
    ctx.ext.sysvipc.waiters.push(Waiter {
        pid: t.pid,
        obj,
        kind,
        woken: None,
        timeout: addr,
    });
    Ok(None)
}

/// Ends the wait of `w`. Its `ppoll` is interrupted if it already sleeps; if it hasn't started
/// yet (pre-4.8 kernels, where an interrupt can be absorbed by the syscall-enter stop), its
/// zeroed timeout makes it return at once.
fn wake(w: &mut Waiter, how: Wake) {
    if w.woken.is_some() {
        return;
    }
    w.woken = Some(how);
    let _ = mem::write(w.pid, w.timeout, &[0u8; 16]);
    const PTRACE_INTERRUPT: i32 = 0x4207;
    unsafe {
        libc::ptrace(PTRACE_INTERRUPT as _, w.pid, 0usize, 0usize);
    }
}

/// `pid` waits no longer. Returns what it was woken with.
fn stop_waiting(ctx: &mut Ctx, pid: i32) -> Option<Wake> {
    let waiters = &mut ctx.ext.sysvipc.waiters;
    let i = waiters.iter().position(|w| w.pid == pid)?;
    waiters.remove(i).woken
}

/// A signal comes before the syscall that replaces `sc` has started: puts the guest's own back, to
/// run after the handler, or its result if it has one already.
pub fn interrupted(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) {
    cancel(sc);
    t.regs.x[..6].copy_from_slice(&sc.args);
    t.regs.x[8] = sc.nr as u64;
    if let Some(Wake::Result(r)) = stop_waiting(ctx, t.pid) {
        t.regs.pc += 4;
        t.regs.set_ret(r);
    }
}

fn wait_done(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) {
    match stop_waiting(ctx, t.pid) {
        Some(Wake::Result(r)) => sc.result = Some(r),
        Some(Wake::Restart) => restart(t, sc),
        None if t.regs.ret() == 0 => sc.result = Some(-(libc::EAGAIN as i64)),
        None => sc.result = Some(-(libc::EINTR as i64)),
    }
}

/// Makes the guest run its original syscall again when it resumes.
pub(super) fn restart(t: &mut Tracee, sc: &Syscall) {
    t.regs.pc -= 4;
    t.regs.x[..6].copy_from_slice(&sc.args);
    t.regs.x[8] = sc.nr as u64;
}

/// Drops waiters whose tracee is gone without [`on_exit`] having run.
fn forget_dead_waiters(ctx: &mut Ctx, t: &Tracee) {
    let tracees = &ctx.tracees;
    ctx.ext
        .sysvipc
        .waiters
        .retain(|w| w.pid == t.pid || tracees.contains_key(&w.pid));
}

/// Calls `f` once per live process (threads share one).
fn for_each_process(ctx: &Ctx, t: &Tracee, mut f: impl FnMut(&Process)) {
    let mut seen: Vec<*const RefCell<Process>> = Vec::new();
    let all = ctx
        .tracees
        .values()
        .map(|x| &x.ext.sysvipc.process)
        .chain(std::iter::once(&t.ext.sysvipc.process));
    for p in all {
        if !seen.contains(&Rc::as_ptr(p)) {
            seen.push(Rc::as_ptr(p));
            f(&p.borrow());
        }
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn page_size() -> u64 {
    match unsafe { libc::sysconf(libc::_SC_PAGESIZE) } {
        n if n > 0 => n as u64,
        _ => crate::arch::PAGE_SIZE,
    }
}

/// `struct ipc64_perm` fields the guest sees.
#[derive(Clone, Debug, Default)]
struct Perm {
    key: i32,
    uid: u32,
    gid: u32,
    cuid: u32,
    cgid: u32,
    mode: u32,
}

impl Perm {
    /// Owned by the creator's effective fake ids.
    fn new(key: i32, flags: i32, t: &Tracee) -> Perm {
        let cred = &t.ext.fake_id0.cred;
        let (uid, gid) = (cred.uid.e, cred.gid.e);
        Perm {
            key,
            uid,
            gid,
            cuid: uid,
            cgid: gid,
            mode: (flags & 0o777) as u32,
        }
    }

    fn encode(&self, out: &mut [u8], seq: u16) {
        put(out, 0, self.key.to_le_bytes());
        put(out, 4, self.uid.to_le_bytes());
        put(out, 8, self.gid.to_le_bytes());
        put(out, 12, self.cuid.to_le_bytes());
        put(out, 16, self.cgid.to_le_bytes());
        put(out, 20, self.mode.to_le_bytes());
        put(out, 24, seq.to_le_bytes());
    }

    /// `IPC_SET`: owner and permission bits from the guest's `ipc64_perm` at `addr`.
    fn set_from(&mut self, pid: i32, addr: u64) -> Result<()> {
        let mut buf = [0u8; PERM_SIZE];
        mem::read(pid, addr, &mut buf)?;
        self.uid = u32::from_le_bytes(buf[4..8].try_into().unwrap());
        self.gid = u32::from_le_bytes(buf[8..12].try_into().unwrap());
        let mode = u32::from_le_bytes(buf[20..24].try_into().unwrap());
        self.mode = (self.mode & !0o777) | (mode & 0o777);
        Ok(())
    }
}

fn put<const N: usize>(out: &mut [u8], offset: usize, bytes: [u8; N]) {
    out[offset..offset + N].copy_from_slice(&bytes);
}

/// The object an id names, valid while its slot keeps the same generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ObjRef {
    slot: usize,
    generation: u16,
}

impl ObjRef {
    fn id(self) -> i64 {
        ((self.slot + 1) | (self.generation as usize) << 12) as i64
    }
}

trait IpcObject {
    fn perm(&self) -> &Perm;
}

struct Slot<T> {
    generation: u16,
    obj: Option<T>,
}

struct Table<T> {
    slots: Vec<Slot<T>>,
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Table { slots: Vec::new() }
    }
}

impl<T: IpcObject> Table<T> {
    /// The object `id` (a guest `int`) names, else `EINVAL`.
    fn lookup(&self, id: u64) -> Result<ObjRef> {
        let id = id as i32;
        let slot = (id & 0xFFF) as usize;
        if id < 0 || id >> 28 != 0 || slot == 0 {
            return Err(Errno::EINVAL);
        }
        let r = ObjRef {
            slot: slot - 1,
            generation: (id >> 12) as u16,
        };
        self.get(r).map(|_| r).ok_or(Errno::EINVAL)
    }

    fn get(&self, r: ObjRef) -> Option<&T> {
        self.slots
            .get(r.slot)
            .filter(|s| s.generation == r.generation)?
            .obj
            .as_ref()
    }

    fn get_mut(&mut self, r: ObjRef) -> Option<&mut T> {
        self.slots
            .get_mut(r.slot)
            .filter(|s| s.generation == r.generation)?
            .obj
            .as_mut()
    }

    /// The object at slot `index` (`*_STAT` commands take an index, not an id).
    fn at_index(&self, index: u64) -> Result<(ObjRef, &T)> {
        let slot = self.slots.get(index as usize).ok_or(Errno::EINVAL)?;
        let obj = slot.obj.as_ref().ok_or(Errno::EINVAL)?;
        Ok((
            ObjRef {
                slot: index as usize,
                generation: slot.generation,
            },
            obj,
        ))
    }

    fn iter(&self) -> impl Iterator<Item = (ObjRef, &T)> {
        self.slots.iter().enumerate().filter_map(|(i, s)| {
            Some((
                ObjRef {
                    slot: i,
                    generation: s.generation,
                },
                s.obj.as_ref()?,
            ))
        })
    }

    /// Highest slot in use, 0 when none (what `*_INFO` commands return).
    fn max_index(&self) -> i64 {
        self.slots
            .iter()
            .rposition(|s| s.obj.is_some())
            .map_or(0, |i| i as i64)
    }

    fn insert(&mut self, obj: T) -> Result<ObjRef> {
        let slot = match self.slots.iter().position(|s| s.obj.is_none()) {
            Some(i) => i,
            None if self.slots.len() < MAX_IDS => {
                self.slots.push(Slot {
                    generation: 0,
                    obj: None,
                });
                self.slots.len() - 1
            }
            None => return Err(Errno(libc::ENOSPC)),
        };
        self.slots[slot].obj = Some(obj);
        Ok(ObjRef {
            slot,
            generation: self.slots[slot].generation,
        })
    }

    fn remove(&mut self, r: ObjRef) -> Option<T> {
        let s = self
            .slots
            .get_mut(r.slot)
            .filter(|s| s.generation == r.generation)?;
        s.generation = s.generation.wrapping_add(1);
        s.obj.take()
    }

    /// The `*get` lookup by key: `Some` when an object with `key` exists (`EEXIST` if the
    /// guest asked for a new one), `None` when one must be created (`ENOENT` if it may not).
    fn find_key(&self, key: i32, flags: i32) -> Result<Option<ObjRef>> {
        if key != IPC_PRIVATE {
            if let Some((r, _)) = self.iter().find(|(_, o)| o.perm().key == key) {
                if flags & IPC_CREAT != 0 && flags & IPC_EXCL != 0 {
                    return Err(Errno::EEXIST);
                }
                return Ok(Some(r));
            }
            if flags & IPC_CREAT == 0 {
                return Err(Errno::ENOENT);
            }
        }
        Ok(None)
    }
}

/// `*ctl` command without the `IPC_64` flag.
fn command(arg: u64) -> i32 {
    arg as i32 & !IPC_64
}
