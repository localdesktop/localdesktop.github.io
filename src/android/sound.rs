//! The guest's sound. PulseAudio runs in the guest and writes its mix to a FIFO in the shared
//! `/tmp`, which `Speaker.java` plays.

use crate::{
    android::{
        microphone,
        proot::process::{arch, run_logged},
        utils::ndk::call_java,
    },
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
    sync::Mutex,
    thread::{self, JoinHandle},
};

/// Without its class, the sink of the agents would be the default instead of the pipe.
const SERVER: &str =
    "PULSE_RUNTIME_PATH=/tmp/pulse exec pulseaudio -n --daemonize=no --exit-idle-time=-1 \\
    --use-pid-file=no --disable-shm=yes --disallow-module-loading=yes \\
    -L module-device-restore -L module-stream-restore \\
    -L 'module-native-protocol-unix auth-anonymous=1' \\
    -L 'module-pipe-sink file=/tmp/localdesktop-sound format=s16le rate=48000 channels=2 \
     sink_properties=device.class=sound' \\
    -L 'module-null-sink sink_name=agents sink_properties=device.description=Agents' \\
    -L 'module-pipe-source source_name=microphone source_properties=device.description=Microphone \
     file=/tmp/localdesktop-microphone format=s16le rate=48000 channels=1' 2>&1";

const FIFO: &str = "tmp/localdesktop-sound";

pub fn play(app: &AndroidApp) {
    // The FIFO stays open, so that its size stays and the reader never sees its end.
    static SERVER_RUN: Mutex<Option<(OwnedFd, JoinHandle<()>)>> = Mutex::new(None);
    let path = format!("{}/{FIFO}", config::arch_fs_root());
    let mut run = SERVER_RUN.lock().unwrap();
    // Again if it ended.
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
        microphone::start(app);
        let thread = thread::spawn(|| {
            let ended = run_logged(arch(SERVER, None), |line| log::info!("{line}"));
            log::info!("PulseAudio ended: {ended:?}");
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

pub fn create_fifo(path: &str) -> Result<OwnedFd, Errno> {
    match mknodat(CWD, path, FileType::Fifo, Mode::RUSR | Mode::WUSR, 0) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(error) => return Err(error),
    }
    let flags = OFlags::RDWR | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let fifo = open(path, flags, Mode::empty())?;
    // What is in the pipe is latency: about 40 ms. With a single page, PulseAudio would only write
    // once it is empty.
    fcntl_setpipe_size(&fifo, 2 * page_size())?;
    Ok(fifo)
}
