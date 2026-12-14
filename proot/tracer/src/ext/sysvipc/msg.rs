//! Message queues. A `msgrcv` with nothing to take waits; every `msgsnd` restarts the
//! receivers waiting on that queue, which then look again.

use std::collections::VecDeque;

use super::{
    block, command, now, wake, Answer, Ctx, IpcObject, Perm, WaitKind, Wake, IPC_INFO, IPC_NOWAIT,
    IPC_RMID, IPC_SET, IPC_STAT, MAX_IDS, PERM_SIZE,
};
use crate::errno::{Errno, Result};
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

const MSG_NOERROR: i32 = 0o10000;
const MSG_EXCEPT: i32 = 0o20000;
const MSG_COPY: i32 = 0o40000;
const MSG_STAT: i32 = 11;
const MSG_INFO: i32 = 12;
const MSG_STAT_ANY: i32 = 13;
/// Linux's defaults: the largest message, and the bytes a queue holds before senders wait.
const MSGMAX: usize = 8192;
const MSGMNB: u64 = 16384;

pub struct Queue {
    perm: Perm,
    messages: VecDeque<Message>,
    /// Bytes of text queued.
    bytes: u64,
    /// Bytes the queue holds before senders wait.
    qbytes: u64,
    stime: i64,
    rtime: i64,
    ctime: i64,
    lspid: i32,
    lrpid: i32,
}

impl IpcObject for Queue {
    fn perm(&self) -> &Perm {
        &self.perm
    }
}

struct Message {
    mtype: i64,
    text: Vec<u8>,
}

pub fn get(ctx: &mut Ctx, t: &Tracee, sc: &Syscall) -> Answer {
    let key = sc.args[0] as i32;
    let flags = sc.args[1] as i32;
    let table = &mut ctx.ext.sysvipc.msg;
    if let Some(r) = table.find_key(key, flags)? {
        return Ok(Some(r.id()));
    }
    let queue = Queue {
        perm: Perm::new(key, flags, t),
        messages: VecDeque::new(),
        bytes: 0,
        qbytes: MSGMNB,
        stime: 0,
        rtime: 0,
        ctime: now(),
        lspid: 0,
        lrpid: 0,
    };
    Ok(Some(table.insert(queue)?.id()))
}

pub fn send(ctx: &mut Ctx, t: &Tracee, sc: &mut Syscall) -> Answer {
    let r = ctx.ext.sysvipc.msg.lookup(sc.args[0])?;
    let addr = sc.args[1];
    let size = sc.args[2] as i64;
    if !(0..=MSGMAX as i64).contains(&size) {
        return Err(Errno::EINVAL);
    }
    let mtype: i64 = mem::read_pod(t.pid, addr)?;
    if mtype < 1 {
        return Err(Errno::EINVAL);
    }
    let mut text = vec![0u8; size as usize];
    mem::read(t.pid, addr + 8, &mut text)?;

    let g = &mut ctx.ext.sysvipc;
    let queue = g.msg.get_mut(r).ok_or(Errno::EINVAL)?;
    if queue.bytes + text.len() as u64 > queue.qbytes {
        if sc.args[3] as i32 & IPC_NOWAIT != 0 {
            return Err(Errno(libc::EAGAIN));
        }
        return block(ctx, t, sc, r, WaitKind::Msg, None);
    }
    queue.bytes += text.len() as u64;
    queue.messages.push_back(Message { mtype, text });
    queue.lspid = t.tgid;
    queue.stime = now();
    for w in g.waiters.iter_mut().filter(|w| w.obj == r) {
        wake(w, Wake::Restart);
    }
    Ok(Some(0))
}

pub fn receive(ctx: &mut Ctx, t: &Tracee, sc: &mut Syscall) -> Answer {
    let r = ctx.ext.sysvipc.msg.lookup(sc.args[0])?;
    let addr = sc.args[1];
    let size = sc.args[2] as i64;
    let mtype = sc.args[3] as i64;
    let flags = sc.args[4] as i32;
    if size < 0 {
        return Err(Errno::EINVAL);
    }
    let copy = flags & MSG_COPY != 0;
    if copy && (flags & IPC_NOWAIT == 0 || flags & MSG_EXCEPT != 0) {
        return Err(Errno::EINVAL);
    }

    let queue = ctx.ext.sysvipc.msg.get_mut(r).ok_or(Errno::EINVAL)?;
    let found = if copy {
        usize::try_from(mtype)
            .ok()
            .filter(|&i| i < queue.messages.len())
    } else {
        pick(&queue.messages, mtype, flags & MSG_EXCEPT != 0)
    };
    let Some(index) = found else {
        if flags & IPC_NOWAIT != 0 {
            return Err(Errno(libc::ENOMSG));
        }
        return block(ctx, t, sc, r, WaitKind::Msg, None);
    };

    let message = &queue.messages[index];
    if message.text.len() > size as usize && flags & MSG_NOERROR == 0 {
        return Err(Errno(libc::E2BIG));
    }
    let n = message.text.len().min(size as usize);
    mem::write_pod(t.pid, addr, &message.mtype)?;
    mem::write(t.pid, addr + 8, &message.text[..n])?;
    if !copy {
        let message = queue.messages.remove(index).expect("index is in range");
        queue.bytes -= message.text.len() as u64;
        queue.lrpid = t.tgid;
        queue.rtime = now();
        for w in ctx.ext.sysvipc.waiters.iter_mut().filter(|w| w.obj == r) {
            wake(w, Wake::Restart);
        }
    }
    Ok(Some(n as i64))
}

/// The message `msgrcv(..., mtype, ...)` takes: the first one for 0, the first of that type
/// (or of another type with `MSG_EXCEPT`) for a positive type, the first of the lowest type up
/// to `-mtype` for a negative one.
fn pick(messages: &VecDeque<Message>, mtype: i64, except: bool) -> Option<usize> {
    match mtype {
        0 => (!messages.is_empty()).then_some(0),
        t if t > 0 => messages.iter().position(|m| (m.mtype == t) != except),
        t => {
            let mut best: Option<(usize, i64)> = None;
            for (i, m) in messages.iter().enumerate() {
                if m.mtype <= -t && best.is_none_or(|(_, b)| m.mtype < b) {
                    best = Some((i, m.mtype));
                }
            }
            best.map(|(i, _)| i)
        }
    }
}

pub fn control(ctx: &mut Ctx, t: &Tracee, sc: &Syscall) -> Answer {
    let cmd = command(sc.args[1]);
    let buf = sc.args[2];
    let table = &ctx.ext.sysvipc.msg;
    match cmd {
        IPC_INFO | MSG_INFO => {
            let (pool, map, tql) = if cmd == MSG_INFO {
                let queues = table.iter().count() as i32;
                let messages = table.iter().map(|(_, q)| q.messages.len() as i32).sum();
                let bytes = table.iter().map(|(_, q)| q.bytes as i32).sum();
                (queues, messages, bytes)
            } else {
                (
                    MAX_IDS as i32 * MSGMNB as i32 / 1024,
                    MSGMNB as i32,
                    MSGMNB as i32,
                )
            };
            let mut out = [0u8; 32];
            for (i, v) in [
                pool,
                map,
                MSGMAX as i32,
                MSGMNB as i32,
                MAX_IDS as i32,
                16,
                tql,
            ]
            .into_iter()
            .enumerate()
            {
                super::put(&mut out, i * 4, v.to_le_bytes());
            }
            super::put(&mut out, 28, 0xffffu16.to_le_bytes());
            mem::write(t.pid, buf, &out)?;
            return Ok(Some(table.max_index()));
        }
        MSG_STAT | MSG_STAT_ANY => {
            let (r, q) = table.at_index(sc.args[0])?;
            mem::write(t.pid, buf, &encode(r.generation, q))?;
            return Ok(Some(r.id()));
        }
        _ => {}
    }
    let r = table.lookup(sc.args[0])?;
    let g = &mut ctx.ext.sysvipc;
    let queue = g.msg.get_mut(r).ok_or(Errno::EINVAL)?;
    match cmd {
        IPC_STAT => mem::write(t.pid, buf, &encode(r.generation, queue))?,
        IPC_SET => set(queue, t.pid, buf)?,
        IPC_RMID => {
            g.msg.remove(r);
            for w in g.waiters.iter_mut().filter(|w| w.obj == r) {
                wake(w, Wake::Result(-(libc::EIDRM as i64)));
            }
        }
        _ => return Err(Errno::EINVAL),
    }
    Ok(Some(0))
}

fn set(queue: &mut Queue, pid: i32, addr: u64) -> Result<()> {
    queue.perm.set_from(pid, addr)?;
    queue.qbytes = mem::read_pod(pid, addr + 88)?;
    queue.ctime = now();
    Ok(())
}

/// `struct msqid64_ds`.
fn encode(seq: u16, q: &Queue) -> [u8; 120] {
    let mut out = [0u8; 120];
    q.perm.encode(&mut out, seq);
    super::put(&mut out, PERM_SIZE, q.stime.to_le_bytes());
    super::put(&mut out, 56, q.rtime.to_le_bytes());
    super::put(&mut out, 64, q.ctime.to_le_bytes());
    super::put(&mut out, 72, q.bytes.to_le_bytes());
    super::put(&mut out, 80, (q.messages.len() as u64).to_le_bytes());
    super::put(&mut out, 88, q.qbytes.to_le_bytes());
    super::put(&mut out, 96, q.lspid.to_le_bytes());
    super::put(&mut out, 100, q.lrpid.to_le_bytes());
    out
}

/// `/proc/sysvipc/msg`, in the kernel's format.
pub fn proc_table(ctx: &Ctx, out: &mut String) {
    use std::fmt::Write;
    out.push_str("       key      msqid perms      cbytes       qnum lspid lrpid   uid   gid  cuid  cgid      stime      rtime      ctime\n");
    for (r, q) in ctx.ext.sysvipc.msg.iter() {
        let p = &q.perm;
        let _ = writeln!(
            out,
            "{:10} {:10}  {:4o}  {:10} {:10} {:5} {:5} {:5} {:5} {:5} {:5} {:10} {:10} {:10}",
            p.key,
            r.id(),
            p.mode,
            q.bytes,
            q.messages.len(),
            q.lspid,
            q.lrpid,
            p.uid,
            p.gid,
            p.cuid,
            p.cgid,
            q.stime,
            q.rtime,
            q.ctime
        );
    }
}
