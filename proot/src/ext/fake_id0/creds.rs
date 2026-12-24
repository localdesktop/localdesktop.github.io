//! `get*id`, `set*id`, `*groups` and `umask`, fully emulated: the syscall is skipped and the
//! guest gets the result from the tracee's fake credentials.

use crate::arch::nr;
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

/// Most supplementary groups `setgroups` accepts (`NGROUPS_MAX`).
const NGROUPS_MAX: usize = 65536;

/// Emulates `sc` when it is one of these syscalls; `Ok(true)` when it did.
pub fn enter(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<bool> {
    let _ = ctx;
    let pid = t.pid;
    let st = &mut t.ext.fake_id0;
    let a = |i: usize| sc.args[i] as u32;
    let root = st.cred.is_root();
    let ret: i64 = match sc.nr {
        nr::GETUID => st.cred.uid.r as i64,
        nr::GETEUID => st.cred.uid.e as i64,
        nr::GETGID => st.cred.gid.r as i64,
        nr::GETEGID => st.cred.gid.e as i64,
        nr::GETRESUID => {
            let ids = st.cred.uid;
            write_ids(pid, &sc.args, [ids.r, ids.e, ids.s])?;
            0
        }
        nr::GETRESGID => {
            let ids = st.cred.gid;
            write_ids(pid, &sc.args, [ids.r, ids.e, ids.s])?;
            0
        }
        nr::SETUID => st.cred.uid.set(root, a(0)).map(|_| 0)?,
        nr::SETGID => st.cred.gid.set(root, a(0)).map(|_| 0)?,
        nr::SETREUID => st.cred.uid.set_re(root, a(0), a(1)).map(|_| 0)?,
        nr::SETREGID => st.cred.gid.set_re(root, a(0), a(1)).map(|_| 0)?,
        nr::SETRESUID => st.cred.uid.set_res(root, a(0), a(1), a(2)).map(|_| 0)?,
        nr::SETRESGID => st.cred.gid.set_res(root, a(0), a(1), a(2)).map(|_| 0)?,
        nr::SETFSUID => st.cred.uid.set_fs(root, a(0)) as i64,
        nr::SETFSGID => st.cred.gid.set_fs(root, a(0)) as i64,
        nr::GETGROUPS => get_groups(pid, &st.cred.groups, sc.args[0] as i32, sc.args[1])?,
        nr::SETGROUPS => {
            if !root {
                return Err(Errno::EPERM);
            }
            st.cred.groups = read_groups(pid, sc.args[0] as i32, sc.args[1])?;
            0
        }
        nr::UMASK => {
            let old = st.umask;
            st.umask = a(0) & 0o777;
            old as i64
        }
        _ => return Ok(false),
    };
    sc.skip(ret);
    Ok(true)
}

fn write_ids(pid: i32, args: &[u64; 6], ids: [u32; 3]) -> Result<()> {
    for (i, id) in ids.iter().enumerate() {
        mem::write_pod(pid, args[i], id)?;
    }
    Ok(())
}

fn get_groups(pid: i32, groups: &[u32], size: i32, list: u64) -> Result<i64> {
    if size < 0 {
        return Err(Errno::EINVAL);
    }
    if size == 0 {
        return Ok(groups.len() as i64);
    }
    if (size as usize) < groups.len() {
        return Err(Errno::EINVAL);
    }
    if !groups.is_empty() {
        mem::write(pid, list, as_bytes(groups))?;
    }
    Ok(groups.len() as i64)
}

fn read_groups(pid: i32, size: i32, list: u64) -> Result<Vec<u32>> {
    if size < 0 || size as usize > NGROUPS_MAX {
        return Err(Errno::EINVAL);
    }
    let mut groups = vec![0u32; size as usize];
    if size > 0 {
        let buf = unsafe {
            std::slice::from_raw_parts_mut(groups.as_mut_ptr().cast::<u8>(), groups.len() * 4)
        };
        mem::read(pid, list, buf)?;
    }
    Ok(groups)
}

fn as_bytes(v: &[u32]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), std::mem::size_of_val(v)) }
}
