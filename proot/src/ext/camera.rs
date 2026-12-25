//! Cameras, for programs that use them with V4L2.
//!
//! A FIFO bound to `/dev/videoN` is a camera with the name of the FIFO. Whoever made it keeps it
//! open for reading and writing, and puts a byte into it for each picture, so programs can wait
//! for one as they do on a device. Their `ioctl` calls are answered here.
//!
//! When a program starts to film, the tracer connects to the socket `NAME.socket` next to the FIFO
//! and sends the width and height, both as `u32`. The answer is a byte that brings a memfd with two
//! pictures in I420, one after the other, or nothing if the camera is taken. From then on the byte
//! in the FIFO says which of the two is ready. The camera is in use while the connection is open.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::fs::{create_dir_all, read_link, write, File};
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::arch::nr;
use crate::config::{Bind, Config};
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::error;
use crate::ext::sysvipc::restart;
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

const MAJOR: u32 = 81;

const QUERYCAP: u32 = 0x8068_5600;
const ENUM_FMT: u32 = 0xc040_5602;
const G_FMT: u32 = 0xc0d0_5604;
const S_FMT: u32 = 0xc0d0_5605;
const REQBUFS: u32 = 0xc014_5608;
const QUERYBUF: u32 = 0xc058_5609;
const QBUF: u32 = 0xc058_560f;
const DQBUF: u32 = 0xc058_5611;
const STREAMON: u32 = 0x4004_5612;
const STREAMOFF: u32 = 0x4004_5613;
const G_PARM: u32 = 0xc0cc_5615;
const S_PARM: u32 = 0xc0cc_5616;
const ENUMINPUT: u32 = 0xc050_561a;
const G_INPUT: u32 = 0x8004_5626;
const S_INPUT: u32 = 0xc004_5627;
const TRY_FMT: u32 = 0xc0d0_5640;
const ENUM_FRAMESIZES: u32 = 0xc02c_564a;
const ENUM_FRAMEINTERVALS: u32 = 0xc034_564b;

const VIDEO_CAPTURE: u32 = 1;
const MEMORY_MMAP: u32 = 1;
const CAP_VIDEO_CAPTURE: u32 = 1;
const CAP_TIMEPERFRAME: u32 = 0x1000;
const CAP_EXT_PIX_FORMAT: u32 = 0x0020_0000;
const CAP_STREAMING: u32 = 0x0400_0000;
const CAP_DEVICE_CAPS: u32 = 0x8000_0000;
const INPUT_TYPE_CAMERA: u32 = 2;
const FIELD_NONE: u32 = 1;
const COLORSPACE_SRGB: u32 = 8;
const FULL_RANGE: u32 = 1;
const HAS_ALL_FIELDS: u32 = 0xfeed_cafe;
const BUF_FLAG_MAPPED: u32 = 0x1;
const BUF_FLAG_QUEUED: u32 = 0x2;
const BUF_FLAG_TIMESTAMP_MONOTONIC: u32 = 0x2000;

const I420: u32 = u32::from_le_bytes(*b"YU12");
const SIZES: [(u32, u32); 3] = [(640, 480), (1280, 720), (1920, 1080)];
const RATE: u32 = 30;
const MAX_BUFFERS: u32 = 4;

/// Programs map their buffers at an offset with these bits, and the buffer's number above
/// [`BUFFER_SHIFT`].
pub const OFFSET: u32 = 0xcaf0_0000;
pub const OFFSET_MASK: u32 = 0xfff0_0000;
const BUFFER_SHIFT: u32 = 16;

fn number(bind: &Bind) -> Option<u32> {
    if bind.host.starts_with("/dev") {
        return None;
    }
    let name = bind.guest.to_str()?;
    name.strip_prefix("/dev/video")?.parse().ok()
}

/// The device number of the camera at a host path.
pub fn number_of(cfg: &Config, host: &Path) -> Option<(u32, u32)> {
    let bind = cfg.binds.iter().find(|it| it.host == host)?;
    number(bind).map(|it| (MAJOR, it))
}

/// Whether the guest has any.
pub fn is_bound(cfg: &Config) -> bool {
    cfg.binds.iter().any(|it| number(it).is_some())
}

/// Shows them where programs look. Android lets no app list `/dev`, so the guest gets the folder of
/// the rootfs when it does.
pub fn init(cfg: &mut Config) {
    let folder = cfg.rootfs.join("dev");
    let numbers: Vec<u32> = cfg.binds.iter().filter_map(number).collect();
    for number in numbers {
        let name = format!("video{number}");
        let about = cfg.tmp_dir.join("cameras").join(&name);
        let uevent = format!("MAJOR={MAJOR}\nMINOR={number}\nDEVNAME={name}\n");
        let shown = create_dir_all(&folder)
            .and_then(|()| write(folder.join(name), ""))
            .and_then(|()| create_dir_all(&about))
            .and_then(|()| write(about.join("uevent"), uevent))
            .and_then(|()| about.canonicalize());
        match shown {
            Ok(host) => cfg.binds.push(Bind {
                host,
                guest: format!("/sys/dev/char/{MAJOR}:{number}").into(),
                ..Default::default()
            }),
            Err(e) => error!("can't show a camera: {e}"),
        }
    }
}

#[derive(Default)]
pub struct Global {
    streams: Vec<Stream>,
}

/// What a process does with a camera.
struct Stream {
    tgid: i32,
    camera: PathBuf,
    size: (u32, u32),
    /// Where the process has them.
    buffers: Vec<u64>,
    queue: VecDeque<u32>,
    pictures: u32,
    source: Option<Source>,
}

struct Source {
    _connection: UnixStream,
    file: File,
    picture: Vec<u8>,
}

/// A C struct of the process.
struct Fields(Vec<u8>);

impl Fields {
    fn get(&self, at: usize) -> u32 {
        let field = self.0[at..at + 4].try_into();
        u32::from_ne_bytes(field.unwrap_or_default())
    }

    fn set(&mut self, at: usize, value: u32) {
        self.0[at..at + 4].copy_from_slice(&value.to_ne_bytes());
    }

    /// Up to 31 bytes and a zero.
    fn set_text(&mut self, at: usize, text: &str) {
        let length = text.len().min(31);
        self.0[at..at + length].copy_from_slice(&text.as_bytes()[..length]);
    }
}

/// The camera that is open as `fd`, and what the process does with it.
fn stream<'a>(ctx: &'a mut Ctx, t: &Tracee, fd: u64) -> Option<&'a mut Stream> {
    let camera = read_link(format!("/proc/{}/fd/{}", t.pid, fd as i32)).ok()?;
    number_of(&ctx.cfg, &camera)?;
    let streams = &mut ctx.ext.camera.streams;
    let known = |it: &Stream| it.tgid == t.tgid && it.camera == camera;
    let index = streams.iter().position(known).unwrap_or_else(|| {
        streams.push(Stream {
            tgid: t.tgid,
            camera,
            size: SIZES[0],
            buffers: Vec::new(),
            queue: VecDeque::new(),
            pictures: 0,
            source: None,
        });
        streams.len() - 1
    });
    streams.get_mut(index)
}

fn maps_buffer(sc: &Syscall) -> bool {
    sc.nr == nr::MMAP && sc.args[5] >> 32 == 0 && sc.args[5] as u32 & OFFSET_MASK == OFFSET
}

pub fn enter(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let request = sc.args[1] as u32;
    // Those of terminals have the same letter, but no size.
    let asks = sc.nr == nr::IOCTL && request >> 8 & 0xff == b'V'.into() && request >> 16 != 0;
    let maps = maps_buffer(sc);
    if !asks && !maps {
        return Ok(());
    }
    let Some(stream) = stream(ctx, t, sc.args[if maps { 4 } else { 0 }]) else {
        return Ok(());
    };
    if maps {
        stream.buffer(sc.args[5] as u32 >> BUFFER_SHIFT & 0xf)?;
        let place = sc.args[3] & !(libc::MAP_TYPE as u64);
        let private = (libc::MAP_PRIVATE | libc::MAP_ANONYMOUS) as u64;
        sc.new_args[3..].copy_from_slice(&[place | private, u64::MAX, 0]);
        sc.need_exit = true;
        return Ok(());
    }
    let mut fields = Fields(vec![0; (request >> 16 & 0x3fff) as usize]);
    mem::read(t.pid, sc.args[2], &mut fields.0)?;
    if request == DQBUF {
        if stream.source.is_none() || fields.get(4) != VIDEO_CAPTURE {
            return Err(Errno::EINVAL);
        }
        sc.new_nr = nr::READ;
        sc.new_args[1] = sc.push(t.pid, &[0])?;
        sc.new_args[2] = 1;
        sc.need_exit = true;
        return Ok(());
    }
    stream.answer(request, &mut fields)?;
    mem::write(t.pid, sc.args[2], &fields.0)?;
    sc.skip(0);
    Ok(())
}

pub fn exit(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) {
    let ret = t.regs.ret();
    if maps_buffer(sc) && ret > 0 {
        if let Some(stream) = stream(ctx, t, sc.args[4]) {
            let index = sc.args[5] as u32 >> BUFFER_SHIFT & 0xf;
            if let Some(buffer) = stream.buffers.get_mut(index as usize) {
                *buffer = ret as u64;
            }
        }
    }
    if sc.nr != nr::IOCTL || sc.args[1] as u32 != DQBUF || sc.new_nr != nr::READ {
        return;
    }
    // Or the kernel would go on with `read` after a signal, with the arguments of `ioctl`.
    t.regs.x[8] = sc.nr as u64;
    if ret == 1 {
        let Some(stream) = stream(ctx, t, sc.args[0]) else {
            return;
        };
        match stream.take(t.pid, sc.new_args[1], sc.args[2]) {
            Ok(true) => sc.result = Some(0),
            // Wait for the next one.
            Ok(false) => restart(t, sc),
            Err(error) => sc.result = Some(error.ret()),
        }
    }
}

/// Nobody films any more once a process is gone.
pub fn on_exit(ctx: &mut Ctx, t: &Tracee) {
    let streams = &mut ctx.ext.camera.streams;
    if streams.iter().any(|it| it.tgid == t.tgid)
        && !ctx.tracees.values().any(|it| it.tgid == t.tgid)
    {
        streams.retain(|it| it.tgid != t.tgid);
    }
}

impl Stream {
    fn buffer(&self, index: u32) -> Result<u64> {
        let buffer = self.buffers.get(index as usize);
        buffer.copied().ok_or(Errno::EINVAL)
    }

    /// A program may have closed the file and opened it again, which nobody tells us.
    fn start_over(&mut self, buffers: u32) {
        self.source = None;
        self.queue.clear();
        self.buffers = vec![0; buffers as usize];
    }

    fn answer(&mut self, request: u32, it: &mut Fields) -> Result<()> {
        match request {
            QUERYCAP => {
                let name = self.camera.file_name().unwrap_or_default();
                let name = name.to_string_lossy();
                let can = CAP_VIDEO_CAPTURE | CAP_EXT_PIX_FORMAT | CAP_STREAMING;
                it.0.fill(0);
                it.set_text(0, "proot-rs");
                it.set_text(16, &name);
                it.set_text(48, &format!("platform:{name}"));
                it.set(80, 0x0006_0000);
                it.set(84, can | CAP_DEVICE_CAPS);
                it.set(88, can);
            }
            ENUMINPUT if it.get(0) == 0 => {
                it.0.fill(0);
                it.set_text(4, "Camera");
                it.set(36, INPUT_TYPE_CAMERA);
            }
            G_INPUT => it.set(0, 0),
            S_INPUT if it.get(0) == 0 => {}
            ENUM_FMT if it.get(0) == 0 && it.get(4) == VIDEO_CAPTURE => {
                it.0[8..].fill(0);
                it.set_text(12, "Planar YUV 4:2:0");
                it.set(44, I420);
            }
            ENUM_FRAMESIZES if it.get(4) == I420 => {
                let size = SIZES.get(it.get(0) as usize).ok_or(Errno::EINVAL)?;
                it.0[8..].fill(0);
                it.set(8, 1);
                it.set(12, size.0);
                it.set(16, size.1);
            }
            ENUM_FRAMEINTERVALS
                if it.get(0) == 0
                    && it.get(4) == I420
                    && SIZES.contains(&(it.get(8), it.get(12))) =>
            {
                it.0[16..].fill(0);
                it.set(16, 1);
                it.set(20, 1);
                it.set(24, RATE);
            }
            G_FMT if it.get(0) == VIDEO_CAPTURE => describe(self.size, it),
            TRY_FMT | S_FMT if it.get(0) == VIDEO_CAPTURE && it.get(16) == I420 => {
                let holds = |size: &&(u32, u32)| size.0 >= it.get(8) && size.1 >= it.get(12);
                let size = *SIZES.iter().find(holds).unwrap_or(&SIZES[SIZES.len() - 1]);
                describe(size, it);
                if request == S_FMT {
                    self.size = size;
                    self.start_over(0);
                }
            }
            G_PARM | S_PARM if it.get(0) == VIDEO_CAPTURE => {
                it.0[4..].fill(0);
                it.set(4, CAP_TIMEPERFRAME);
                it.set(12, 1);
                it.set(16, RATE);
            }
            REQBUFS if it.get(4) == VIDEO_CAPTURE && it.get(8) == MEMORY_MMAP => {
                let count = it.get(0).min(MAX_BUFFERS);
                self.start_over(count);
                it.set(0, count);
                it.set(12, 1);
            }
            QUERYBUF | QBUF if it.get(4) == VIDEO_CAPTURE => {
                let index = it.get(0);
                self.buffer(index)?;
                if request == QBUF {
                    if self.queue.contains(&index) {
                        return Err(Errno::EINVAL);
                    }
                    self.queue.push_back(index);
                }
                let queued = match self.queue.contains(&index) {
                    true => BUF_FLAG_QUEUED,
                    false => 0,
                };
                self.describe_buffer(it, index, queued);
            }
            STREAMON if it.get(0) == VIDEO_CAPTURE => {
                if self.source.is_none() {
                    self.source = Some(Source::open(&self.camera, self.size)?);
                    self.pictures = 0;
                }
            }
            STREAMOFF => {
                self.source = None;
                self.queue.clear();
            }
            ENUM_FMT | G_FMT | S_FMT | REQBUFS | QUERYBUF | QBUF | STREAMON | G_PARM | S_PARM
            | ENUMINPUT | S_INPUT | TRY_FMT | ENUM_FRAMESIZES | ENUM_FRAMEINTERVALS => {
                return Err(Errno::EINVAL);
            }
            _ => return Err(Errno(libc::ENOTTY)),
        }
        Ok(())
    }

    /// `struct v4l2_buffer`.
    fn describe_buffer(&self, it: &mut Fields, index: u32, flags: u32) {
        let mapped = match self.buffers[index as usize] {
            0 => 0,
            _ => BUF_FLAG_MAPPED,
        };
        it.0.fill(0);
        it.set(0, index);
        it.set(4, VIDEO_CAPTURE);
        it.set(12, flags | mapped | BUF_FLAG_TIMESTAMP_MONOTONIC);
        it.set(16, FIELD_NONE);
        it.set(60, MEMORY_MMAP);
        it.set(64, OFFSET | index << BUFFER_SHIFT);
        it.set(72, length(self.size));
    }

    /// The oldest buffer in the queue gets the picture that the byte at `ready` names. Without one
    /// the picture is lost.
    fn take(&mut self, pid: i32, ready: u64, to: u64) -> Result<bool> {
        let which = mem::read_pod::<u8>(pid, ready)?;
        let source = self.source.as_mut().ok_or(Errno::EINVAL)?;
        let Some(index) = self.queue.pop_front() else {
            return Ok(false);
        };
        let length = source.picture.len() as u64;
        let at = u64::from(which) * length;
        source.file.read_exact_at(&mut source.picture, at)?;
        mem::write(pid, self.buffers[index as usize], &source.picture)?;

        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: valid out pointer.
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
        let mut fields = Fields(vec![0; 88]);
        self.describe_buffer(&mut fields, index, 0);
        fields.set(8, length as u32);
        fields.0[24..32].copy_from_slice(&now.tv_sec.to_ne_bytes());
        fields.0[32..40].copy_from_slice(&(now.tv_nsec / 1000).to_ne_bytes());
        fields.set(56, self.pictures);
        self.pictures += 1;
        mem::write(pid, to, &fields.0)?;
        Ok(true)
    }
}

/// Bytes of a picture.
fn length((width, height): (u32, u32)) -> u32 {
    width * height * 3 / 2
}

/// `struct v4l2_pix_format`, in a `struct v4l2_format`.
fn describe(size: (u32, u32), it: &mut Fields) {
    it.0[8..].fill(0);
    it.set(8, size.0);
    it.set(12, size.1);
    it.set(16, I420);
    it.set(20, FIELD_NONE);
    it.set(24, size.0);
    it.set(28, length(size));
    it.set(32, COLORSPACE_SRGB);
    it.set(36, HAS_ALL_FIELDS);
    it.set(48, FULL_RANGE);
}

impl Source {
    fn open(camera: &Path, size: (u32, u32)) -> Result<Source> {
        let mut socket = camera.as_os_str().to_owned();
        socket.push(".socket");
        let mut connection = UnixStream::connect(socket)?;
        // Every process of the guest waits meanwhile.
        connection.set_read_timeout(Some(Duration::from_secs(1)))?;
        // It is closed already if the camera is taken.
        let _ = connection.write_all(&[size.0.to_ne_bytes(), size.1.to_ne_bytes()].concat());
        Ok(Source {
            file: receive_file(&connection).ok_or(Errno(libc::EBUSY))?,
            picture: vec![0; length(size) as usize],
            _connection: connection,
        })
    }
}

/// The file that comes with the next byte.
fn receive_file(connection: &UnixStream) -> Option<File> {
    let mut byte = 0u8;
    let mut data = libc::iovec {
        iov_base: &mut byte as *mut u8 as *mut c_void,
        iov_len: 1,
    };
    let mut control = [0u64; 4];
    // SAFETY: `message` points to buffers that outlive the call, and `control` has room for one
    // descriptor, which nobody else owns.
    unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &mut data;
        message.msg_iovlen = 1;
        message.msg_control = control.as_mut_ptr().cast();
        message.msg_controllen = std::mem::size_of_val(&control) as _;
        let fd = connection.as_raw_fd();
        if libc::recvmsg(fd, &mut message, libc::MSG_CMSG_CLOEXEC) != 1 {
            return None;
        }
        let header = libc::CMSG_FIRSTHDR(&message);
        if header.is_null() || (*header).cmsg_type != libc::SCM_RIGHTS {
            return None;
        }
        let file = libc::CMSG_DATA(header).cast::<i32>().read_unaligned();
        Some(File::from_raw_fd(file))
    }
}
