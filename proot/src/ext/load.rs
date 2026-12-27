//! `/proc/{loadavg,stat,uptime}`, which Android hides from apps. The averages are those of the whole
//! device. The times are those of all processes we may see, shared out evenly, as nobody tells on
//! which processor they were spent.

use std::fmt::Write;
use std::fs::{read_dir, read_to_string, File};
use std::path::Path;

use crate::ctx::Ctx;

/// In what `/proc` counts, a hundredth of a second: spent in programs, and in the kernel for them.
type Times = [u64; 2];

#[derive(Default)]
pub struct Global {
    last: Times,
    /// Never less than before, unlike the sum of the processes that are left.
    all: Times,
}

/// Nothing if it isn't one of them, or not hidden.
pub fn file(ctx: &mut Ctx, guest: &Path) -> Option<Vec<u8>> {
    let name = guest.strip_prefix("/proc").ok()?.to_str()?;
    if !matches!(name, "loadavg" | "stat" | "uptime") || File::open(guest).is_ok() {
        return None;
    }
    // SAFETY: valid out pointers, and sysconf has no preconditions.
    let (info, boot, now, processors) = unsafe {
        let mut info: libc::sysinfo = std::mem::zeroed();
        let [mut boot, mut now]: [libc::timespec; 2] = std::mem::zeroed();
        libc::sysinfo(&mut info);
        libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut boot);
        libc::clock_gettime(libc::CLOCK_REALTIME, &mut now);
        let processors = libc::sysconf(libc::_SC_NPROCESSORS_CONF).max(1) as u64;
        (info, boot, now, processors)
    };
    if name == "loadavg" {
        let [one, five, fifteen] = info.loads.map(|it| it as f64 / 65536.0);
        let (threads, last) = (info.procs, std::process::id());
        let averages = format!("{one:.2} {five:.2} {fifteen:.2}");
        return Some(format!("{averages} 1/{threads} {last}\n").into());
    }

    let load = &mut ctx.ext.load;
    let sum = spent();
    for ((all, last), now) in load.all.iter_mut().zip(&mut load.last).zip(sum) {
        *all += now.saturating_sub(*last);
        *last = now;
    }
    let [user, system] = load.all;
    let up = boot.tv_sec as u64 * 100 + boot.tv_nsec as u64 / 10_000_000;
    let idle = (up * processors).saturating_sub(user + system);
    if name == "uptime" {
        let [up, idle] = [up, idle].map(|it| it as f64 / 100.0);
        return Some(format!("{up:.2} {idle:.2}\n").into());
    }
    let mut text = format!("cpu  {user} 0 {system} {idle} 0 0 0 0 0 0\n");
    let [user, system, idle] = [user, system, idle].map(|it| it / processors);
    for number in 0..processors {
        let _ = writeln!(text, "cpu{number} {user} 0 {system} {idle} 0 0 0 0 0 0");
    }
    let btime = now.tv_sec - boot.tv_sec;
    let _ = writeln!(text, "btime {btime}\nprocs_running 1\nprocs_blocked 0");
    Some(text.into())
}

/// By all processes, and by the children they waited for.
fn spent() -> Times {
    let mut sum = [0; 2];
    for process in read_dir("/proc").into_iter().flatten().flatten() {
        let is_process = process.file_name().as_encoded_bytes()[0].is_ascii_digit();
        let about = is_process.then(|| read_to_string(process.path().join("stat")).ok());
        // Its name may have spaces.
        let about = about.flatten().unwrap_or_default();
        let fields = about.rsplit(')').next().unwrap_or_default();
        for (index, time) in fields.split_whitespace().skip(11).take(4).enumerate() {
            sum[index % 2] += time.parse().unwrap_or(0);
        }
    }
    sum
}
