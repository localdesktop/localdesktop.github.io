//! Credentials that cross sockets: `SO_PEERCRED` shows a guest peer's fake ids,
//! `SCM_CREDENTIALS` the guest sends carry the real ones (the kernel refuses others), and the
//! audit socket root programs open reports "not supported" instead of a permission error. The one
//! for changes of the hardware, which Android forbids and KWin can't do without, is a Unix socket
//! that nobody writes to.

use super::PerSyscall;
use crate::ctx::Ctx;
use crate::errno::Result;
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

const NETLINK_AUDIT: u64 = 9;
const NETLINK_KOBJECT_UEVENT: u64 = 15;
const SOCK_TYPE_MASK: u64 = 0xf;
const SCM_CREDENTIALS: i32 = 2;
/// `sizeof(struct msghdr)` and the offset of `msg_control` in it.
const MSGHDR_SIZE: usize = 56;
const MSG_CONTROL: usize = 32;
const CMSGHDR_SIZE: usize = 16;
const UCRED_SIZE: usize = 12;
const MAX_CONTROLLEN: u64 = 1024;

/// `socket` and `getsockopt`, at enter.
pub fn enter(sc: &mut Syscall) {
    let a = sc.args;
    let state = if sc.nr == crate::arch::nr::SOCKET {
        let netlink = (a[0] == libc::AF_NETLINK as u64).then_some(a[2]);
        if netlink == Some(NETLINK_KOBJECT_UEVENT) {
            sc.set_arg(0, libc::AF_UNIX as u64);
            sc.set_arg(1, a[1] & !SOCK_TYPE_MASK | libc::SOCK_DGRAM as u64);
            sc.set_arg(2, 0);
        }
        (netlink == Some(NETLINK_AUDIT)).then_some(PerSyscall::Audit)
    } else {
        (a[1] == libc::SOL_SOCKET as u64 && a[2] == libc::SO_PEERCRED as u64)
            .then_some(PerSyscall::PeerCred)
    };
    if let Some(s) = state {
        sc.ext.fake_id0 = s;
        sc.need_exit = true;
    }
}

/// `bind` to a netlink address, which a Unix socket always finds invalid.
pub fn enter_bind(t: &Tracee, sc: &mut Syscall) {
    if mem::read_pod::<u16>(t.pid, sc.args[1]) == Ok(libc::AF_NETLINK as u16) {
        sc.ext.fake_id0 = PerSyscall::Uevent;
        sc.need_exit = true;
    }
}

/// `getsockopt(SO_PEERCRED)` succeeded: a peer that is a guest process shows its fake ids.
pub fn exit_peercred(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall, ret: i64) {
    if ret != 0 {
        return;
    }
    let addr = sc.args[3];
    let Ok(len) = mem::read_pod::<u32>(t.pid, sc.args[4]) else {
        return;
    };
    if (len as usize) < UCRED_SIZE {
        return;
    }
    let Ok(mut cred) = mem::read_pod::<[u32; 3]>(t.pid, addr) else {
        return;
    };
    let pid = cred[0] as i32;
    let peer = if pid == t.pid {
        Some(&t.ext.fake_id0.cred)
    } else {
        ctx.tracees.get(&pid).map(|p| &p.ext.fake_id0.cred)
    };
    if let Some(peer) = peer {
        cred[1] = peer.uid.e;
        cred[2] = peer.gid.e;
        let _ = mem::write_pod(t.pid, addr, &cred);
    }
}

/// `sendmsg` with `SCM_CREDENTIALS`: put the real uid and gid in, as PRoot does, so the kernel
/// accepts the message.
pub fn enter_sendmsg(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let mut hdr = [0u8; MSGHDR_SIZE];
    mem::read(t.pid, sc.arg(1), &mut hdr)?;
    let control = u64_at(&hdr, MSG_CONTROL);
    let len = u64_at(&hdr, MSG_CONTROL + 8);
    if control == 0 || len < CMSGHDR_SIZE as u64 || len > MAX_CONTROLLEN {
        return Ok(());
    }
    let mut buf = vec![0u8; len as usize];
    mem::read(t.pid, control, &mut buf)?;
    let g = &ctx.ext.fake_id0;
    if !set_real_creds(&mut buf, g.real_uid, g.real_gid) {
        return Ok(());
    }
    let new_control = sc.push(t.pid, &buf)?;
    hdr[MSG_CONTROL..MSG_CONTROL + 8].copy_from_slice(&new_control.to_ne_bytes());
    let new_hdr = sc.push(t.pid, &hdr)?;
    sc.set_arg(1, new_hdr);
    Ok(())
}

/// Rewrites every well-formed `SCM_CREDENTIALS` in a control buffer. Returns whether any was.
fn set_real_creds(buf: &mut [u8], uid: u32, gid: u32) -> bool {
    let mut changed = false;
    let mut pos = 0;
    while pos + CMSGHDR_SIZE <= buf.len() {
        let len = u64_at(buf, pos) as usize;
        if len < CMSGHDR_SIZE || len > buf.len() - pos {
            break;
        }
        let level = i32::from_ne_bytes(buf[pos + 8..pos + 12].try_into().unwrap());
        let kind = i32::from_ne_bytes(buf[pos + 12..pos + 16].try_into().unwrap());
        if level == libc::SOL_SOCKET && kind == SCM_CREDENTIALS && len == CMSGHDR_SIZE + UCRED_SIZE
        {
            let data = pos + CMSGHDR_SIZE;
            buf[data + 4..data + 8].copy_from_slice(&uid.to_ne_bytes());
            buf[data + 8..data + 12].copy_from_slice(&gid.to_ne_bytes());
            changed = true;
        }
        pos += (len + 7) & !7;
    }
    changed
}

fn u64_at(b: &[u8], off: usize) -> u64 {
    u64::from_ne_bytes(b[off..off + 8].try_into().unwrap())
}
