//! Semaphore sets. A `semop` that can't proceed waits; whenever values change, the waiters'
//! operations are retried in arrival order and applied on their behalf when possible.

use std::cell::RefCell;

use super::{
    block, command, now, wake, Answer, Ctx, IpcObject, ObjRef, Perm, Process, WaitKind, Wake,
    IPC_INFO, IPC_NOWAIT, IPC_RMID, IPC_SET, IPC_STAT, MAX_IDS, PERM_SIZE,
};
use crate::arch::nr;
use crate::errno::{Errno, Result};
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

const SEM_UNDO: i16 = 0x1000;
const GETPID: i32 = 11;
const GETVAL: i32 = 12;
const GETALL: i32 = 13;
const GETNCNT: i32 = 14;
const GETZCNT: i32 = 15;
const SETVAL: i32 = 16;
const SETALL: i32 = 17;
const SEM_STAT: i32 = 18;
const SEM_INFO: i32 = 19;
const SEM_STAT_ANY: i32 = 20;
const SEMMSL: usize = 32000;
const SEMOPM: u64 = 500;
const SEMVMX: i32 = 32767;

pub struct Set {
    perm: Perm,
    values: Vec<u16>,
    /// Process that last changed each semaphore.
    pids: Vec<i32>,
    otime: i64,
    ctime: i64,
}

impl IpcObject for Set {
    fn perm(&self) -> &Perm {
        &self.perm
    }
}

/// `struct sembuf`.
#[derive(Clone, Copy, Debug)]
pub struct Sembuf {
    num: u16,
    op: i16,
    flags: i16,
}

/// A `SEM_UNDO` adjustment of one semaphore, owned by a process.
#[derive(Clone, Debug)]
pub struct Undo {
    obj: ObjRef,
    num: u16,
    adjust: i32,
}

enum Outcome {
    Done,
    Fail(Errno),
    /// Would block on semaphore `num`, waiting for zero or for an increase.
    Block {
        num: u16,
        zero: bool,
    },
}

pub fn get(ctx: &mut Ctx, t: &Tracee, sc: &Syscall) -> Answer {
    let key = sc.args[0] as i32;
    let nsems = sc.args[1] as i32;
    let flags = sc.args[2] as i32;
    if nsems < 0 || nsems as usize > SEMMSL {
        return Err(Errno::EINVAL);
    }
    let table = &mut ctx.ext.sysvipc.sem;
    if let Some(r) = table.find_key(key, flags)? {
        if nsems as usize > table.get(r).map_or(0, |s| s.values.len()) {
            return Err(Errno::EINVAL);
        }
        return Ok(Some(r.id()));
    }
    if nsems == 0 {
        return Err(Errno::EINVAL);
    }
    let n = nsems as usize;
    let set = Set {
        perm: Perm::new(key, flags, t),
        values: vec![0; n],
        pids: vec![0; n],
        otime: 0,
        ctime: now(),
    };
    Ok(Some(table.insert(set)?.id()))
}

/// `semop` and `semtimedop`.
pub fn op(ctx: &mut Ctx, t: &Tracee, sc: &mut Syscall) -> Answer {
    let r = ctx.ext.sysvipc.sem.lookup(sc.args[0])?;
    let nsops = sc.args[2];
    if nsops == 0 {
        return Err(Errno::EINVAL);
    }
    if nsops > SEMOPM {
        return Err(Errno(libc::E2BIG));
    }
    let sops = read_sops(t.pid, sc.args[1], nsops as usize)?;
    let timeout = if sc.nr == nr::SEMTIMEDOP && sc.args[3] != 0 {
        Some(read_timeout(t.pid, sc.args[3])?)
    } else {
        None
    };

    let set = ctx.ext.sysvipc.sem.get_mut(r).ok_or(Errno::EINVAL)?;
    if sops.iter().any(|s| s.num as usize >= set.values.len()) {
        return Err(Errno(libc::EFBIG));
    }
    if !undo_in_range(&t.ext.sysvipc.process.borrow(), r, &sops) {
        return Err(Errno(libc::ERANGE));
    }
    match apply(&mut set.values, &sops) {
        Outcome::Done => {
            committed(set, &sops, t.tgid);
            record_undo(&t.ext.sysvipc.process, r, &sops);
            retry_waiters(ctx, r);
            Ok(Some(0))
        }
        Outcome::Fail(e) => Err(e),
        Outcome::Block { .. } => block(ctx, t, sc, r, WaitKind::Sem(sops), timeout),
    }
}

pub fn control(ctx: &mut Ctx, t: &Tracee, sc: &mut Syscall) -> Answer {
    let num = sc.args[1] as i32;
    let cmd = command(sc.args[2]);
    let arg = sc.args[3];
    let table = &ctx.ext.sysvipc.sem;
    match cmd {
        IPC_INFO | SEM_INFO => {
            let (sets, sems) = if cmd == SEM_INFO {
                (
                    table.iter().count() as i32,
                    table.iter().map(|(_, s)| s.values.len() as i32).sum(),
                )
            } else {
                (20, SEMVMX)
            };
            let max_ids = MAX_IDS as i32;
            let semmsl = SEMMSL as i32;
            let info = [
                max_ids * semmsl,
                max_ids,
                max_ids * semmsl,
                max_ids * semmsl,
                semmsl,
                SEMOPM as i32,
                semmsl,
                sets,
                SEMVMX,
                sems,
            ];
            let mut out = [0u8; 40];
            for (i, v) in info.into_iter().enumerate() {
                super::put(&mut out, i * 4, v.to_le_bytes());
            }
            mem::write(t.pid, arg, &out)?;
            return Ok(Some(table.max_index()));
        }
        SEM_STAT | SEM_STAT_ANY => {
            let (r, set) = table.at_index(sc.args[0])?;
            mem::write(t.pid, arg, &encode(r, set))?;
            return Ok(Some(r.id()));
        }
        _ => {}
    }
    let r = table.lookup(sc.args[0])?;
    let set = ctx.ext.sysvipc.sem.get_mut(r).ok_or(Errno::EINVAL)?;
    let index = usize::try_from(num).ok().filter(|&i| i < set.values.len());
    match cmd {
        IPC_STAT => mem::write(t.pid, arg, &encode(r, set))?,
        IPC_SET => {
            set.perm.set_from(t.pid, arg)?;
            set.ctime = now();
        }
        IPC_RMID => {
            ctx.ext.sysvipc.sem.remove(r);
            for w in ctx.ext.sysvipc.waiters.iter_mut().filter(|w| w.obj == r) {
                wake(w, Wake::Result(-(libc::EIDRM as i64)));
            }
        }
        GETVAL => return Ok(Some(set.values[index.ok_or(Errno::EINVAL)?] as i64)),
        GETPID => return Ok(Some(set.pids[index.ok_or(Errno::EINVAL)?] as i64)),
        GETNCNT | GETZCNT => {
            let index = index.ok_or(Errno::EINVAL)? as u16;
            return Ok(Some(waiting_on(ctx, r, index, cmd == GETZCNT)));
        }
        GETALL => {
            let bytes: Vec<u8> = set.values.iter().flat_map(|v| v.to_le_bytes()).collect();
            mem::write(t.pid, arg, &bytes)?;
        }
        SETVAL => {
            let i = index.ok_or(Errno::EINVAL)?;
            let value = arg as i32;
            if !(0..=SEMVMX).contains(&value) {
                return Err(Errno(libc::ERANGE));
            }
            set.values[i] = value as u16;
            set.pids[i] = t.tgid;
            set.ctime = now();
            retry_waiters(ctx, r);
        }
        SETALL => {
            let mut bytes = vec![0u8; set.values.len() * 2];
            mem::read(t.pid, arg, &mut bytes)?;
            let values: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| u16::from_le_bytes(c))
                .collect();
            if values.iter().any(|&v| v as i32 > SEMVMX) {
                return Err(Errno(libc::ERANGE));
            }
            set.values = values;
            set.ctime = now();
            retry_waiters(ctx, r);
        }
        _ => return Err(Errno::EINVAL),
    }
    Ok(Some(0))
}

/// Applies the `SEM_UNDO` adjustments of a process that exited.
pub(super) fn apply_undo(ctx: &mut Ctx, undo: Vec<Undo>) {
    let mut touched: Vec<ObjRef> = Vec::new();
    for u in undo {
        let Some(set) = ctx.ext.sysvipc.sem.get_mut(u.obj) else {
            continue;
        };
        let Some(v) = set.values.get_mut(u.num as usize) else {
            continue;
        };
        *v = (*v as i32 + u.adjust).clamp(0, SEMVMX) as u16;
        if !touched.contains(&u.obj) {
            touched.push(u.obj);
        }
    }
    for r in touched {
        retry_waiters(ctx, r);
    }
}

/// Runs the operations of the tracees waiting on `r` that have become possible.
fn retry_waiters(ctx: &mut Ctx, r: ObjRef) {
    let g = &mut ctx.ext.sysvipc;
    loop {
        let mut progress = false;
        for w in g
            .waiters
            .iter_mut()
            .filter(|w| w.obj == r && w.woken.is_none())
        {
            let WaitKind::Sem(sops) = &w.kind else {
                continue;
            };
            let Some(waiter) = ctx.tracees.get(&w.pid) else {
                continue;
            };
            let Some(set) = g.sem.get_mut(r) else { return };
            match apply(&mut set.values, sops) {
                Outcome::Done => {
                    committed(set, sops, waiter.tgid);
                    record_undo(&waiter.ext.sysvipc.process, r, sops);
                    wake(w, Wake::Result(0));
                    progress = true;
                }
                Outcome::Fail(e) => wake(w, Wake::Result(e.ret())),
                Outcome::Block { .. } => {}
            }
        }
        if !progress {
            return;
        }
    }
}

/// `GETNCNT`/`GETZCNT`: waiters blocked on semaphore `num` for an increase / for zero.
fn waiting_on(ctx: &Ctx, r: ObjRef, num: u16, zero: bool) -> i64 {
    let g = &ctx.ext.sysvipc;
    let Some(set) = g.sem.get(r) else { return 0 };
    let blocked = |sops: &[Sembuf]| {
        let mut values = set.values.clone();
        matches!(apply(&mut values, sops), Outcome::Block { num: n, zero: z } if n == num && z == zero)
    };
    g.waiters
        .iter()
        .filter(|w| w.obj == r && w.woken.is_none())
        .filter(|w| matches!(&w.kind, WaitKind::Sem(sops) if blocked(sops)))
        .count() as i64
}

/// All of `sops` at once, or none.
fn apply(values: &mut [u16], sops: &[Sembuf]) -> Outcome {
    let mut new = values.to_vec();
    for s in sops {
        let current = new[s.num as usize] as i32;
        let nowait = s.flags as i32 & IPC_NOWAIT != 0;
        let blocked = if s.op == 0 {
            current != 0
        } else {
            current + (s.op as i32) < 0
        };
        if blocked {
            return if nowait {
                Outcome::Fail(Errno(libc::EAGAIN))
            } else {
                Outcome::Block {
                    num: s.num,
                    zero: s.op == 0,
                }
            };
        }
        let value = current + s.op as i32;
        if value > SEMVMX {
            return Outcome::Fail(Errno(libc::ERANGE));
        }
        new[s.num as usize] = value as u16;
    }
    values.copy_from_slice(&new);
    Outcome::Done
}

fn committed(set: &mut Set, sops: &[Sembuf], tgid: i32) {
    for s in sops {
        set.pids[s.num as usize] = tgid;
    }
    set.otime = now();
}

/// Whether the `SEM_UNDO` adjustments of `sops` stay within `[-SEMVMX, SEMVMX]` (else `ERANGE`).
fn undo_in_range(p: &Process, r: ObjRef, sops: &[Sembuf]) -> bool {
    sops.iter().filter(|s| s.flags & SEM_UNDO != 0).all(|s| {
        let adjust = p
            .undo
            .iter()
            .find(|u| u.obj == r && u.num == s.num)
            .map_or(0, |u| u.adjust);
        (-SEMVMX..=SEMVMX).contains(&(adjust - s.op as i32))
    })
}

fn record_undo(process: &RefCell<Process>, r: ObjRef, sops: &[Sembuf]) {
    let mut p = process.borrow_mut();
    for s in sops.iter().filter(|s| s.flags & SEM_UNDO != 0 && s.op != 0) {
        let adjust = |a: i32| (a - s.op as i32).clamp(-SEMVMX, SEMVMX);
        match p.undo.iter_mut().find(|u| u.obj == r && u.num == s.num) {
            Some(u) => u.adjust = adjust(u.adjust),
            None => p.undo.push(Undo {
                obj: r,
                num: s.num,
                adjust: adjust(0),
            }),
        }
    }
    p.undo.retain(|u| u.adjust != 0);
}

fn read_sops(pid: i32, addr: u64, n: usize) -> Result<Vec<Sembuf>> {
    let mut bytes = vec![0u8; n * 6];
    mem::read(pid, addr, &mut bytes)?;
    Ok(bytes
        .as_chunks::<6>()
        .0
        .iter()
        .map(|c| Sembuf {
            num: u16::from_le_bytes([c[0], c[1]]),
            op: i16::from_le_bytes([c[2], c[3]]),
            flags: i16::from_le_bytes([c[4], c[5]]),
        })
        .collect())
}

fn read_timeout(pid: i32, addr: u64) -> Result<[i64; 2]> {
    let ts: [i64; 2] = mem::read_pod(pid, addr)?;
    if ts[0] < 0 || !(0..1_000_000_000).contains(&ts[1]) {
        return Err(Errno::EINVAL);
    }
    Ok(ts)
}

/// `struct semid64_ds`.
fn encode(r: ObjRef, set: &Set) -> [u8; 88] {
    let mut out = [0u8; 88];
    set.perm.encode(&mut out, r.generation);
    super::put(&mut out, PERM_SIZE, set.otime.to_le_bytes());
    super::put(&mut out, 56, set.ctime.to_le_bytes());
    super::put(&mut out, 64, (set.values.len() as u64).to_le_bytes());
    out
}

/// `/proc/sysvipc/sem`, in the kernel's format.
pub fn proc_table(ctx: &Ctx, out: &mut String) {
    use std::fmt::Write;
    out.push_str(
        "       key      semid perms      nsems   uid   gid  cuid  cgid      otime      ctime\n",
    );
    for (r, s) in ctx.ext.sysvipc.sem.iter() {
        let p = &s.perm;
        let _ = writeln!(
            out,
            "{:10} {:10}  {:4o} {:10} {:5} {:5} {:5} {:5} {:10} {:10}",
            p.key,
            r.id(),
            p.mode,
            s.values.len(),
            p.uid,
            p.gid,
            p.cuid,
            p.cgid,
            s.otime,
            s.ctime
        );
    }
}
