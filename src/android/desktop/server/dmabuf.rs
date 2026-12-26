//! The buffers of GPUs. Without one that Linux can use they are only for KWin, which knows no others
//! for what it draws itself: they are shared memory then, for which PRoot fakes a device (see
//! `proot/src/ext/ioctl.rs`).

use std::{
    fs::File,
    io::{self, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::fs::MetadataExt,
    },
    ptr::from_mut,
    sync::{Arc, Mutex, PoisonError},
};

use rustix::fs::{memfd_create, MemfdFlags};
use wayland_protocols::wp::linux_dmabuf::zv1::server::{
    zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_feedback_v1::{TrancheFlags, ZwpLinuxDmabufFeedbackV1},
    zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{
    super::gpu::{gpu_device, has_gpu, request},
    surface::Buffer,
    Inert, Server,
};

/// What takes the place of `/dev/udmabuf`. KWin compares its number with ours.
pub const UDMABUF: &str = "/dev/null";

const DMA_BUF_SYNC: u32 = 0x4008_6200;

/// Before and after reading what the GPU drew.
pub(super) fn sync(buffer: &OwnedFd, starts: bool) {
    const READ: u64 = 1;
    const END: u64 = 4;
    let mut flags = if starts { READ } else { READ | END };
    request(buffer, DMA_BUF_SYNC, from_mut(&mut flags).cast());
}

/// The names of BGRA and BGRX, one row after the other, which is modifier 0.
const FORMATS: [u32; 2] = [u32::from_le_bytes(*b"AR24"), u32::from_le_bytes(*b"XR24")];

fn describe(feedback: &ZwpLinuxDmabufFeedbackV1) -> io::Result<()> {
    let table: Vec<u8> = FORMATS
        .iter()
        .flat_map(|format| [*format as u64, 0])
        .flat_map(u64::to_ne_bytes)
        .collect();
    let mut file = File::from(memfd_create("formats", MemfdFlags::CLOEXEC)?);
    file.write_all(&table)?;
    let device = gpu_device().unwrap_or(UDMABUF);
    let device = std::fs::metadata(device)?.rdev().to_ne_bytes().to_vec();
    feedback.format_table(file.as_fd(), table.len() as u32);
    feedback.main_device(device.clone());
    feedback.tranche_target_device(device);
    feedback.tranche_formats([0u16, 1].into_iter().flat_map(u16::to_ne_bytes).collect());
    feedback.tranche_flags(TrancheFlags::empty());
    feedback.tranche_done();
    feedback.done();
    Ok(())
}

/// The memory of a buffer to be, where it starts there, and its bytes per row.
type Plane = Mutex<Option<(Arc<OwnedFd>, i32, i32)>>;

impl GlobalDispatch<ZwpLinuxDmabufV1, ()> for Server {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwpLinuxDmabufV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let dmabuf = init.init(resource, ());
        // Per the linux-dmabuf-unstable-v1 spec, v4 clients use feedback instead of legacy events.
        if dmabuf.version() < 4 {
            for format in FORMATS {
                dmabuf.format(format);
                if dmabuf.version() >= 3 {
                    dmabuf.modifier(format, 0, 0);
                }
            }
        }
    }
}

impl Dispatch<ZwpLinuxDmabufV1, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpLinuxDmabufV1,
        request: zwp_linux_dmabuf_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use zwp_linux_dmabuf_v1::Request::{CreateParams, GetDefaultFeedback, GetSurfaceFeedback};
        match request {
            CreateParams { params_id } => {
                init.init(params_id, Plane::default());
            }
            GetDefaultFeedback { id } | GetSurfaceFeedback { id, .. } => {
                if let Err(error) = describe(&init.init(id, Inert(()))) {
                    log::warn!("Failed to describe the buffers: {error}");
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpLinuxBufferParamsV1, Plane> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        params: &ZwpLinuxBufferParamsV1,
        request: zwp_linux_buffer_params_v1::Request,
        plane: &Plane,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use zwp_linux_buffer_params_v1::{
            Error::InvalidWlBuffer,
            Request::{Add, Create, CreateImmed},
        };
        let mut plane = plane.lock().unwrap_or_else(PoisonError::into_inner);
        match request {
            Add {
                fd, offset, stride, ..
            } => *plane = Some((Arc::new(fd), offset as i32, stride as i32)),
            CreateImmed {
                buffer_id,
                width,
                height,
                format,
                ..
            } => {
                let buffer = plane.take().and_then(|(file, offset, stride)| {
                    let opaque = format == FORMATS[1];
                    Buffer::map(&file, offset, stride, (width, height), opaque, has_gpu())
                });
                match buffer {
                    Some(buffer) => {
                        init.init(buffer_id, Inert(buffer));
                    }
                    None => params.post_error(InvalidWlBuffer, "The memory can't be used"),
                }
            }
            Create { .. } => params.failed(),
            _ => {}
        }
    }
}
