//! The buffers of GPUs, only for KWin: it knows no others for what it draws itself. Without a GPU
//! they are shared memory, for which PRoot fakes a device (see `proot/tracer/src/ext/ioctl.rs`).

use std::{
    fs::File,
    io::{self, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::fs::MetadataExt,
    },
    sync::{Arc, Mutex, PoisonError},
};

use rustix::fs::{memfd_create, MemfdFlags};
use wayland_protocols::wp::linux_dmabuf::zv1::server::{
    zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_feedback_v1::{TrancheFlags, ZwpLinuxDmabufFeedbackV1},
    zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, Resource};

use super::{surface::Buffer, Inert, Server};

/// What takes the place of `/dev/udmabuf`. KWin compares its number with ours.
pub const UDMABUF: &str = "/dev/null";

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
    let device = std::fs::metadata(UDMABUF)?.rdev().to_ne_bytes().to_vec();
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
                    log::warn!("Failed to describe the buffers for KWin: {error}");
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
                    Buffer::map(&file, offset, stride, (width, height), opaque)
                });
                match buffer {
                    Some(buffer) => {
                        init.init(buffer_id, Inert(buffer));
                    }
                    None => params.post_error(InvalidWlBuffer, "This is no shared memory"),
                }
            }
            Create { .. } => params.failed(),
            _ => {}
        }
    }
}
