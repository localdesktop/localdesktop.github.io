use super::{account::Account, desktops};
use crate::android::{
    camera, controllers,
    desktop::{
        gpu::{chip_for_mesa, has_gpu, GPU},
        UDMABUF,
    },
    utils::application_context::get_application_context,
};
use crate::core::config;
use std::fs;
use std::io::{self, BufRead, BufReader};
use std::process::{Child, Command, ExitStatus, Stdio};

/// Files that Android hides from apps: where ours are, which they stand for and what they say.
pub const FAKE_FILES: &[(&str, &str, &str)] = &[
    // libsystemd reads it to find out that systemd didn't start what asks.
    ("proc/.cgroup", "/proc/1/cgroup", "0::/\n"),
    ("proc/.loadavg", "/proc/loadavg", "0.12 0.07 0.02 2/165 765\n"),
    (
        "proc/.stat",
        "/proc/stat",
        "cpu  1957 0 2877 93280 262 342 254 87 0 0\ncpu0 31 0 226 12027 82 10 4 9 0 0\nbtime 1700000000\n",
    ),
    ("proc/.uptime", "/proc/uptime", "124.08 932.80\n"),
    (
        "proc/.version",
        "/proc/version",
        "Linux version 6.2.1 (proot@termux) (gcc (GCC) 12.2.1 20230201, GNU ld (GNU Binutils) 2.40) #1 SMP PREEMPT_DYNAMIC Wed, 01 Mar 2023 00:00:00 +0000\n",
    ),
    (
        "proc/.vmstat",
        "/proc/vmstat",
        "nr_free_pages 1743136\nnr_zone_inactive_anon 179281\nnr_zone_active_anon 7183\n",
    ),
    // The ids of files whose owner a user namespace doesn't know.
    ("proc/.overflowuid", "/proc/sys/kernel/overflowuid", "65534\n"),
    ("proc/.overflowgid", "/proc/sys/kernel/overflowgid", "65534\n"),
    ("proc/.sysctl_entry_cap_last_cap", "/proc/sys/kernel/cap_last_cap", "40\n"),
    (
        "proc/.sysctl_inotify_max_user_watches",
        "/proc/sys/fs/inotify/max_user_watches",
        "4096\n",
    ),
    // libpci exits when it can't read this inside Firefox's GPU probe, which then turns off
    // hardware rendering and WebGL. An empty list lets it go on.
    ("proc/.pci_devices", "/proc/bus/pci/devices", ""),
];

/// PRoot, before its options.
fn proot() -> Command {
    let context = get_application_context();
    let libraries = &context.native_library_dir;
    let mut process = Command::new(libraries.join("libproot_rs.so"));
    process
        .env("PROOT_LOADER", libraries.join("libproot_rs_loader.so"))
        .env("PROOT_TMP_DIR", &context.data_dir);
    process
}

/// Whether PRoot works on this device. Tried with a program of Android, before anything is
/// downloaded. It is in our folder, as those of Linux will be.
pub fn is_supported() -> bool {
    let program = get_application_context().data_dir.join("true");
    let output = fs::copy("/system/bin/toybox", &program)
        .and_then(|_| proot().args(["-r", "/"]).arg(&program).output());
    log::info!("PRoot support check: {output:?}");
    let supported = output.is_ok_and(|it| it.status.success());
    if !supported {
        log::error!("Device Unsupported");
    }
    supported
}

/// A shell command inside Arch Linux, as root or as the desktop's user.
pub fn arch(command: &str, user: Option<&Account>) -> Command {
    let root = config::arch_fs_root();
    let (name, home) = user.map_or(("root", "/root"), |it| (it.name.as_str(), it.home.as_str()));
    let mut process = proot();
    process
        .args(["-r", root])
        .args([
            "--bind=/dev",
            "--bind=/proc",
            "--bind=/sys",
            // For nearly every script, and where the sandboxes of browsers let programs read.
            "--bind=/system/fonts:/usr/share/fonts/android",
        ])
        .arg(format!("--bind={root}/tmp:/dev/shm"))
        // Android checks on every call whether we may, so this works as soon as the user agrees.
        .arg("--bind=/sdcard:/android")
        .arg(format!("--bind=/sdcard:{home}/Android"))
        // SD cards and USB sticks.
        .args(["--bind=/storage", "--bind=/mnt/media_rw"])
        .arg("--bind=/dev/urandom:/dev/random")
        .arg("--bind=/proc/self/fd:/dev/fd")
        .arg("--bind=/proc/self/fd/0:/dev/stdin")
        .arg("--bind=/proc/self/fd/1:/dev/stdout")
        .arg("--bind=/proc/self/fd/2:/dev/stderr")
        .arg(format!("--bind={root}/sys/.empty:/sys/fs/selinux"));
    if has_gpu() {
        process.arg(format!("--bind={GPU}:/dev/dri/renderD128"));
        if let Some(chip) = chip_for_mesa() {
            process.env("PROOT_GPU_CHIP", chip.to_string());
        }
    } else if desktops::chosen().command.is_some() {
        process.arg(format!("--bind={UDMABUF}:/dev/udmabuf"));
    }
    process.args(camera::binds()).args(controllers::binds());
    for (fake, real, _) in FAKE_FILES {
        process.arg(format!("--bind={root}/{fake}:{real}"));
    }

    process
        .args(["/usr/bin/env", "-i"])
        .arg(format!("HOME={home}"))
        .arg(format!("USER={name}"))
        .arg(format!("LOGNAME={name}"))
        .arg("LANG=C.UTF-8")
        .arg("TERM=xterm-256color")
        .arg("PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/usr/local/games:/usr/games:/system/bin:/system/xbin")
        .arg("TMPDIR=/tmp")
        // Android SELinux blocks open("/proc/self/fd/N", O_RDONLY) on memfd, so Firefox's
        // parent falls back to /dev/shm while content processes skip that probe and check
        // memfd seals (F_GET_SEALS), crashing every tab since Mozilla Bug 2045119.
        .arg("MOZ_SHM_NO_SEALS=1")
        // libudev has to believe that our `/sys/class/input` is the kernel's.
        .arg("SYSTEMD_DEVICE_VERIFY_SYSFS=0");
    if user.is_some() {
        // Unlike runuser, it doesn't stay as one more process: see `session::LIMIT`.
        process.args(["chroot", &format!("--userspec={name}"), "/"]);
    }
    process.args(["sh", "-c", command]);
    process
}

/// Run it to the end, and pass on every line it prints.
pub fn run_logged(mut process: Command, log: impl Fn(String)) -> io::Result<ExitStatus> {
    let mut child = process.stdout(Stdio::piped()).spawn()?;
    read_lines(&mut child, log)?;
    child.wait()
}

pub fn read_lines(child: &mut Child, log: impl Fn(String)) -> io::Result<()> {
    if let Some(output) = child.stdout.take() {
        for line in BufReader::new(output).split(b'\n') {
            log(String::from_utf8_lossy(&line?)
                .trim_end_matches('\r')
                .to_string());
        }
    }
    Ok(())
}
