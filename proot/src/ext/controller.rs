//! Game controllers, as Linux programs know them.
//!
//! The folder bound to `/dev/input` has a folder `eventN` for each. A program that opens it gets a
//! FIFO of its own in there, and reads it as it would the device. Whoever made the folder writes
//! what changes into all of them, as `struct input_event`, and deletes those that nobody reads any
//! more. The `ioctl` calls are answered here: all are the controller that every game knows, and
//! nothing is pressed.

use std::ffi::CString;
use std::fs::{read_link, rename, File, OpenOptions};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::arch::nr;
use crate::config::Config;
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

const NAME: &[u8] = b"Microsoft X-Box 360 pad\0";
/// USB, the vendor, the product and its version.
const ID: [u16; 4] = [3, 0x045e, 0x028e, 0x0114];
/// `BTN_A`, `B`, `X`, `Y`, `TL`, `TR`, `SELECT`, `START`, `MODE`, `THUMBL` and `THUMBR`.
const KEYS: &[u16] = &[
    0x130, 0x131, 0x133, 0x134, 0x136, 0x137, 0x13a, 0x13b, 0x13c, 0x13d, 0x13e,
];
/// `ABS_X`, `Y`, `Z`, `RX`, `RY`, `RZ`, `HAT0X` and `HAT0Y`.
const AXES: &[u16] = &[0, 1, 2, 3, 4, 5, 0x10, 0x11];
/// `struct input_absinfo`: the value, the least, the most, and how much of it is noise.
const STICK: [i32; 6] = [0, -32768, 32767, 16, 128, 0];
const TRIGGER: [i32; 6] = [0, 0, 255, 0, 0, 0];
const HAT: [i32; 6] = [0, -1, 1, 0, 0, 0];

/// The FIFO of an `openat`. It stays open until the program has it, or it might be deleted.
pub type PerSyscall = Option<Rc<File>>;

fn folder(cfg: &Config) -> Option<&Path> {
    let mut binds = cfg.binds.iter();
    let bind = binds.find(|it| it.guest.as_os_str() == "/dev/input");
    bind.map(|it| it.host.as_path())
}

/// The device number of the controller at a host path, or of the one that a FIFO is for.
pub fn number_of(cfg: &Config, host: &Path) -> Option<(u32, u32)> {
    let mut below = host.strip_prefix(folder(cfg)?).ok()?.iter();
    let number = below.next()?.to_str()?.strip_prefix("event")?;
    number.parse::<u32>().ok().map(|it| (13, 64 + it))
}

/// Android lets no app list these. libudev has to find `/sys/class/input` in there, and gives up
/// when it can't read them, so the guest gets those of the rootfs.
pub fn listed(cfg: &Config, guest: &Path) -> Option<PathBuf> {
    let name = guest.strip_prefix("/sys").ok()?;
    let ours = [Path::new("class"), Path::new("bus")].contains(&name) && folder(cfg).is_some();
    ours.then(|| cfg.rootfs.join("sys").join(name))
}

/// Before path translation.
pub fn enter(ctx: &Ctx, t: &Tracee, sc: &mut Syscall) -> Result<()> {
    let request = sc.args[1] as u32;
    if sc.nr != nr::IOCTL || request >> 8 & 0xff != b'E'.into() {
        return Ok(());
    }
    let file = read_link(format!("/proc/{}/fd/{}", t.pid, sc.args[0] as i32));
    if !file.is_ok_and(|it| number_of(&ctx.cfg, &it).is_some()) {
        return Ok(());
    }
    let size = (request >> 16 & 0x3fff) as usize;
    let (mut answer, tells_size) = answer(request as u8, size)?;
    answer.truncate(size);
    mem::write(t.pid, sc.args[2], &answer)?;
    sc.skip(if tells_size { answer.len() as i64 } else { 0 });
    Ok(())
}

/// What to write, and whether its size is the result.
fn answer(request: u8, size: usize) -> Result<(Vec<u8>, bool)> {
    let bits = |set: &[u16]| {
        let mut bits = vec![0; size];
        for bit in set.iter().map(|it| usize::from(*it)) {
            if let Some(byte) = bits.get_mut(bit / 8) {
                *byte |= 1 << (bit % 8);
            }
        }
        Ok((bits, true))
    };
    let axis = |about: [i32; 6]| Ok((about.map(i32::to_ne_bytes).concat(), false));
    match request {
        0x01 => Ok((0x01_0001u32.to_ne_bytes().to_vec(), false)),
        0x02 => Ok((ID.map(u16::to_ne_bytes).concat(), false)),
        0x06 => Ok((NAME.to_vec(), true)),
        // It has no place in a port, and no serial number.
        0x07 | 0x08 => Err(Errno::ENOENT),
        // `EV_SYN`, `EV_KEY` and `EV_ABS`.
        0x20 => bits(&[0, 1, 3]),
        0x21 => bits(KEYS),
        0x23 => bits(AXES),
        // Its properties, what is pressed or lit, and the other kinds.
        0x09 | 0x18..=0x3f => bits(&[]),
        0x40 | 0x41 | 0x43 | 0x44 => axis(STICK),
        0x42 | 0x45 => axis(TRIGGER),
        0x50 | 0x51 => axis(HAT),
        // To have it alone, and the clock of the events, which is always the monotonic one.
        0x90 | 0xa0 => Ok((Vec::new(), false)),
        _ => Err(Errno::EINVAL),
    }
}

/// After path translation.
pub fn enter_post(ctx: &Ctx, t: &Tracee, sc: &mut Syscall) -> Result<()> {
    let flags = sc.args[2] as i32;
    if sc.nr != nr::OPENAT || flags & (libc::O_PATH | libc::O_DIRECTORY) != 0 {
        return Ok(());
    }
    let is_device = |host: &Path| number_of(&ctx.cfg, host).is_some() && host.is_dir();
    let opened = sc.path(1).filter(|it| is_device(&it.host));
    let Some(device) = opened.map(|it| it.host.clone()) else {
        return Ok(());
    };
    let new = format!("controller-{}", std::process::id());
    let new = ctx.cfg.tmp_dir.join(new);
    let name = CString::new(new.as_os_str().as_bytes()).map_err(|_| Errno::EINVAL)?;
    // SAFETY: a valid string. Without the FIFO, opening it fails.
    unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    let fifo = OpenOptions::new().read(true).write(true).open(&new)?;
    let host = device.join(fifo.metadata()?.ino().to_string());
    rename(new, &host)?;
    let path = sc.push_cstr(t.pid, host.as_os_str().as_bytes())?;
    sc.set_arg(1, path);
    // As its own writer it never sees the end of the FIFO.
    sc.set_arg(2, (flags & !libc::O_ACCMODE | libc::O_RDWR) as u64);
    sc.ext.controller = Some(Rc::new(fifo));
    sc.need_exit = true;
    Ok(())
}
