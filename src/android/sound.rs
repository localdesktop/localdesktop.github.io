//! The guest's sound. PulseAudio runs in the guest, next to whatever desktop is configured, and
//! writes its mix to a FIFO in the shared `/tmp`, which `Speaker.java` plays.

use crate::{
    android::{proot::process::ArchProcess, utils::ndk::call_java},
    core::config,
};
use android_activity::AndroidApp;
use rustix::{
    fs::{mknodat, open, FileType, Mode, OFlags, CWD},
    io::Errno,
    param::page_size,
    pipe::fcntl_setpipe_size,
};
use std::{
    os::fd::OwnedFd,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
};

/// The server is installed here and not with the desktop, so that every desktop has it, and a
/// missing network costs the sound only. It can't be next to `pipewire-pulse`, which
/// `pulse-native-provider` pins. Newer package lists only if needed: they don't match the rest of
/// the system. `--overwrite` is for the files of an install that was cut short.
const SERVER: &str = "pacman -Q pulseaudio pulseaudio-alsa >/dev/null || {
    for old in pulse-native-provider pipewire-pulse; do pacman -Rdd --noconfirm $old; done
    install() { pacman $1 --noconfirm --noprogressbar --overwrite '*' pulseaudio pulseaudio-alsa; }
    install -S || install -Sy
} 2>&1
PULSE_RUNTIME_PATH=/tmp/pulse exec pulseaudio -n --daemonize=no --exit-idle-time=-1 \\
    --use-pid-file=no --disable-shm=yes --disallow-module-loading=yes \\
    -L module-device-restore -L module-stream-restore \\
    -L 'module-native-protocol-unix auth-anonymous=1' \\
    -L 'module-pipe-sink file=/tmp/localdesktop-sound format=s16le rate=48000 channels=2' 2>&1";

const FIFO: &str = "tmp/localdesktop-sound";

pub fn play(app: &AndroidApp) {
    // The FIFO stays open, so that its size stays and the reader never sees its end.
    static SERVER_RUN: Mutex<Option<(OwnedFd, JoinHandle<()>)>> = Mutex::new(None);
    let path = format!("{}/{FIFO}", config::arch_fs_root());
    let mut run = SERVER_RUN.lock().unwrap();
    // Again if it ended, for example because there was no network to install it.
    if run
        .as_ref()
        .map_or(true, |(_, thread)| thread.is_finished())
    {
        let fifo = match create_fifo(&path) {
            Ok(fifo) => fifo,
            Err(error) => {
                log::error!("No sound, failed to create {path}: {error}");
                return;
            }
        };
        let thread = thread::spawn(|| {
            ArchProcess {
                command: SERVER.to_string(),
                user: None,
                log: Some(Arc::new(|line| log::info!("{line}"))),
            }
            .run();
        });
        *run = Some((fifo, thread));
    }
    call_java(app, "Speaker", "play", |env| {
        Ok(vec![env.new_string(&path)?.into()])
    });
}

pub fn pause(app: &AndroidApp) {
    call_java(app, "Speaker", "pause", |_| Ok(vec![]));
}

fn create_fifo(path: &str) -> Result<OwnedFd, Errno> {
    match mknodat(CWD, path, FileType::Fifo, Mode::RUSR | Mode::WUSR, 0) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(error) => return Err(error),
    }
    let fifo = open(path, OFlags::RDWR | OFlags::CLOEXEC, Mode::empty())?;
    // What is in the pipe is latency: about 40 ms. With a single page, PulseAudio would only write
    // once it is empty.
    fcntl_setpipe_size(&fifo, 2 * page_size())?;
    Ok(fifo)
}
