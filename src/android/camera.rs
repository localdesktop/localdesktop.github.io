//! The phone's cameras, for Linux programs. PRoot answers what those ask a camera, and tells us
//! when one films: see `proot/src/ext/camera.rs`. `Camera.java` takes the pictures.

use std::{
    fs,
    io::{self, IoSlice, Read},
    mem,
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    slice,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, MutexGuard, OnceLock, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

use android_activity::AndroidApp;
use jni::{
    objects::{JByteBuffer, JClass},
    sys::jint,
    JNIEnv,
};
use rustix::{
    event::{poll, PollFd, PollFlags},
    fs::{memfd_create, MemfdFlags},
    io::{ioctl_fionread, pwrite, read, write},
    net::{sendmsg, SendAncillaryBuffer, SendAncillaryMessage, SendFlags},
    param::page_size,
    pipe::fcntl_setpipe_size,
};

use super::{
    desktop::shell::in_use,
    sound::create_fifo,
    utils::{
        application_context::get_application_context,
        ndk::{call_java, java_class, with_activity},
    },
};

const NAMES: [&str; 2] = ["Front camera", "Back camera"];
/// Programs give up after a second without a picture.
const TICK: Duration = Duration::from_millis(400);
/// A program that takes no picture for so long pauses, or forgot to say that it is done.
const PATIENCE: Duration = Duration::from_secs(3);

static CAMERAS: OnceLock<Vec<Camera>> = OnceLock::new();
static VISIBLE: AtomicBool = AtomicBool::new(true);

struct Camera {
    /// In `NAMES`.
    which: usize,
    /// There is a byte in it while a program still has to take a picture.
    fifo: OwnedFd,
    listener: UnixListener,
    film: Mutex<Option<Film>>,
}

struct Film {
    size: [u32; 2],
    file: OwnedFd,
    picture: Vec<u8>,
    /// Which of the two in the file comes next.
    next: u8,
    sent: Instant,
}

fn folder() -> PathBuf {
    get_application_context().data_dir.join("camera")
}

/// Before the session starts, which gets those with a FIFO.
pub fn start(android_app: &AndroidApp) {
    if CAMERAS.get().is_some() {
        return;
    }
    let cameras = (0..NAMES.len()).filter(|which| exists(android_app, *which));
    let cameras = cameras.filter_map(|which| match Camera::open(which) {
        Ok(camera) => Some(camera),
        Err(error) => {
            log::error!("No {}: {error}", NAMES[which]);
            None
        }
    });
    for camera in CAMERAS.get_or_init(|| cameras.collect()) {
        let android_app = android_app.clone();
        thread::spawn(move || loop {
            if let Err(error) = camera.serve(&android_app) {
                log::warn!("{} stopped: {error}", NAMES[camera.which]);
            }
        });
    }
}

pub fn is_visible() -> bool {
    VISIBLE.load(Ordering::Relaxed)
}

/// Nobody films or records while the user doesn't see the desktop. Android only sees to that if our
/// accessibility service is off.
pub fn set_visible(visible: bool) {
    VISIBLE.store(visible, Ordering::Relaxed);
}

fn exists(android_app: &AndroidApp, which: usize) -> bool {
    with_activity(android_app, |env, activity| {
        let class = java_class(env, activity, "Camera")?;
        let args = [activity.into(), (which as jint).into()];
        env.call_static_method(class, "exists", "(Landroid/app/Activity;I)Z", &args)?
            .z()
    })
    .unwrap_or(false)
}

/// Options of PRoot.
pub fn binds() -> impl Iterator<Item = String> {
    let cameras = CAMERAS.get().into_iter().flatten().enumerate();
    cameras.map(|(number, it)| {
        format!(
            "--bind={}:/dev/video{number}",
            folder().join(NAMES[it.which]).display()
        )
    })
}

impl Camera {
    fn open(which: usize) -> io::Result<Self> {
        fs::create_dir_all(folder())?;
        let path = folder().join(NAMES[which]);
        let socket = path.with_extension("socket");
        let _ = fs::remove_file(&socket);
        let fifo = create_fifo(&path.to_string_lossy())?;
        fcntl_setpipe_size(&fifo, page_size())?;
        Ok(Self {
            which,
            fifo,
            listener: UnixListener::bind(socket)?,
            film: Mutex::new(None),
        })
    }

    fn film(&self) -> MutexGuard<'_, Option<Film>> {
        self.film.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for a program that films, until it is done.
    fn serve(&self, android_app: &AndroidApp) -> io::Result<()> {
        let (mut connection, _) = self.listener.accept()?;
        let mut size = [0; 8];
        connection.read_exact(&mut size)?;
        let size = [0, 4].map(|at| u32::from_ne_bytes(size[at..at + 4].try_into().unwrap()));
        // A picture that nobody took.
        let _ = read(&self.fifo, &mut [0; 8]);
        let film = Film::new(size)?;
        film.share(&connection)?;
        *self.film() = Some(film);
        let result = self.run(android_app, &connection, size);
        self.stop(android_app);
        in_use::set(NAMES[self.which], false);
        *self.film() = None;
        // Whoever still waits for a picture finds out that there is none.
        if self.is_taken() {
            write(&self.fifo, &[0])?;
        }
        result
    }

    fn run(
        &self,
        android_app: &AndroidApp,
        connection: &UnixStream,
        size: [u32; 2],
    ) -> io::Result<()> {
        let mut taken = Instant::now();
        loop {
            if self.is_taken() {
                taken = Instant::now();
            }
            let on = taken.elapsed() < PATIENCE;
            in_use::set(NAMES[self.which], on);
            if on && is_visible() {
                call_java(android_app, "Camera", "film", |_| {
                    let [width, height] = size.map(|it| (it as jint).into());
                    Ok(vec![(self.which as jint).into(), width, height])
                });
            } else {
                self.stop(android_app);
            }
            if on {
                self.send_grey();
            }
            let mut files = [
                PollFd::new(connection, PollFlags::IN),
                PollFd::new(&self.listener, PollFlags::IN),
                // One byte fills it, so there is room once the program goes on.
                PollFd::new(&self.fifo, PollFlags::OUT),
            ];
            match on {
                true => poll(&mut files[..2], TICK.as_millis() as i32)?,
                false => poll(&mut files, -1)?,
            };
            if !files[0].revents().is_empty() {
                return Ok(());
            }
            if !files[1].revents().is_empty() {
                if !on {
                    return Ok(());
                }
                // The other program learns that it is taken.
                drop(self.listener.accept()?);
            }
        }
    }

    fn stop(&self, android_app: &AndroidApp) {
        call_java(android_app, "Camera", "stop", |_| {
            Ok(vec![(self.which as jint).into()])
        });
    }

    /// Before the first picture, without the user's permission, and in the background.
    fn send_grey(&self) {
        if let Some(film) = &mut *self.film() {
            if self.is_taken() && film.sent.elapsed() > TICK {
                film.picture.fill(0x80);
                self.send(film);
            }
        }
    }

    /// Whether the program has the last picture.
    fn is_taken(&self) -> bool {
        ioctl_fionread(&self.fifo).is_ok_and(|bytes| bytes == 0)
    }

    fn send(&self, film: &mut Film) {
        let at = u64::from(film.next) * film.picture.len() as u64;
        let sent = pwrite(&film.file, &film.picture, at);
        if let Err(error) = sent.and_then(|_| write(&self.fifo, &[film.next])) {
            log::warn!("{} lost a picture: {error}", NAMES[self.which]);
        }
        film.next ^= 1;
        film.sent = Instant::now();
    }
}

impl Film {
    fn new(size: [u32; 2]) -> io::Result<Self> {
        Ok(Self {
            size,
            file: memfd_create("camera", MemfdFlags::CLOEXEC)?,
            picture: vec![0; (size[0] * size[1] * 3 / 2) as usize],
            next: 0,
            sent: Instant::now(),
        })
    }

    fn share(&self, connection: &UnixStream) -> io::Result<()> {
        let files = [self.file.as_fd()];
        let mut space = [0; rustix::cmsg_space!(ScmRights(1))];
        let mut control = SendAncillaryBuffer::new(&mut space);
        control.push(SendAncillaryMessage::ScmRights(&files));
        let data = [IoSlice::new(&[0])];
        sendmsg(connection, &data, &mut control, SendFlags::empty())?;
        Ok(())
    }
}

/// A part of a picture of Android: how bright it is, or one of its two colors.
struct Plane<'a> {
    bytes: &'a [u8],
    size: [usize; 2],
    /// From one pixel to the next, across and down.
    steps: [usize; 2],
}

impl Plane<'_> {
    /// Turns it to the right by that many degrees, and fills a picture with its middle.
    fn draw(&self, turn: i32, to: &mut [u8], [width, height]: [usize; 2]) {
        // Where the columns and rows come from, as each depends on one side only.
        let [mut columns, mut rows] = [0, 1].map(|side| (self.size[side], self.steps[side]));
        if turn % 180 != 0 {
            mem::swap(&mut columns, &mut rows);
        }
        let scale = (columns.0 as f32 / width as f32).min(rows.0 as f32 / height as f32);
        let places = |length: usize, (from, step): (usize, usize), back: bool| {
            let start = (from as f32 - length as f32 * scale) / 2.0;
            let place = |at| ((start + (at as f32 + 0.5) * scale) as usize).min(from - 1);
            let mut places: Vec<_> = (0..length).map(|at| place(at) * step).collect();
            if back {
                places.reverse();
            }
            places
        };
        let columns = places(width, columns, turn == 90 || turn == 180);
        let rows = places(height, rows, turn >= 180);
        for (line, row) in to.chunks_exact_mut(width).zip(&rows) {
            for (pixel, column) in line.iter_mut().zip(&columns) {
                *pixel = self.bytes[row + column];
            }
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_Camera_nativeOnPicture(
    env: JNIEnv,
    _class: JClass,
    which: jint,
    width: jint,
    height: jint,
    turn: jint,
    y: JByteBuffer,
    y_row: jint,
    u: JByteBuffer,
    v: JByteBuffer,
    uv_row: jint,
    uv_pixel: jint,
) {
    let mut cameras = CAMERAS.get().into_iter().flatten();
    let Some(camera) = cameras.find(|it| it.which == which as usize) else {
        return;
    };
    let mut film = camera.film();
    let Some(film) = &mut *film else {
        return;
    };
    if !camera.is_taken() {
        return;
    }
    let size = film.size.map(|it| it as usize);
    let half = size.map(|it| it / 2);
    let (first, rest) = film.picture.split_at_mut(size[0] * size[1]);
    let (second, third) = rest.split_at_mut(half[0] * half[1]);
    let from = [width as usize, height as usize];
    let from_half = from.map(|it| it / 2);
    let steps = [uv_pixel as usize, uv_row as usize];
    for (buffer, from, steps, to, size) in [
        (y, from, [1, y_row as usize], first, size),
        (u, from_half, steps, second, half),
        (v, from_half, steps, third, half),
    ] {
        let start = env.get_direct_buffer_address(&buffer);
        let (Ok(start), Ok(length)) = (start, env.get_direct_buffer_capacity(&buffer)) else {
            return;
        };
        let plane = Plane {
            bytes: unsafe { slice::from_raw_parts(start, length) },
            size: from,
            steps,
        };
        plane.draw(turn, to, size);
    }
    camera.send(film);
}
