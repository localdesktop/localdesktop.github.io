//! Surfaces, their pixels, and the `xdg_toplevel` that shows one full screen.

use std::{
    arch::aarch64::{uint8x16x4_t, vld4q_u8, vst4q_u8},
    ffi::c_void,
    os::fd::OwnedFd,
    ptr::{null_mut, NonNull},
};

use rustix::{
    fs::fstat,
    mm::{mmap, munmap, MapFlags, ProtFlags},
};
use wayland_protocols::xdg::shell::server::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};
use wayland_server::{
    backend::ClientId,
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::{self, WlCompositor},
        wl_shm::{self, WlShm},
        wl_shm_pool::{self, WlShmPool},
        wl_surface::{self, WlSurface},
    },
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use super::server::{add_area, Area, Inert, Server, EVERYTHING};

/// Pixels a client drew, in memory it shares with us.
pub struct Buffer {
    memory: NonNull<c_void>,
    length: usize,
    offset: usize,
    stride: usize,
    pub width: i32,
    pub height: i32,
}

unsafe impl Send for Buffer {}
unsafe impl Sync for Buffer {}

impl Buffer {
    /// `None` if the file is too small. One that shrinks later would crash us, as in most
    /// compositors.
    fn map(file: &OwnedFd, offset: i32, stride: i32, width: i32, height: i32) -> Option<Self> {
        let (offset, stride) = (offset as usize, stride as usize);
        let length = offset + stride * height as usize;
        if fstat(file).ok()?.st_size < length as i64 {
            return None;
        }
        let memory = unsafe {
            mmap(
                null_mut(),
                length,
                ProtFlags::READ,
                MapFlags::SHARED,
                file,
                0,
            )
        };
        Some(Self {
            memory: NonNull::new(memory.ok()?)?,
            length,
            offset,
            stride,
            width,
            height,
        })
    }

    /// Copy the pixels from (`x`, `y`) on into `row`, and return how many there are.
    ///
    /// Linux apps draw blue first, Android's windows have red first. Swapped by hand, because
    /// neither a debug nor our size-optimized release build does 16 pixels at once by itself.
    pub fn read(&self, x: i32, y: i32, row: &mut [[u8; 4]]) -> usize {
        if !(0..self.width).contains(&x) || !(0..self.height).contains(&y) {
            return 0;
        }
        let count = row.len().min((self.width - x) as usize);
        let start = self.offset + y as usize * self.stride + x as usize * 4;
        let (chunks, rest) = row[..count].as_chunks_mut::<16>();
        unsafe {
            let mut from = self.memory.as_ptr().cast::<u8>().add(start);
            for chunk in chunks {
                let uint8x16x4_t(blue, green, red, alpha) = vld4q_u8(from);
                let pixels = uint8x16x4_t(red, green, blue, alpha);
                vst4q_u8(chunk.as_mut_ptr().cast(), pixels);
                from = from.add(64);
            }
            for pixel in rest {
                let [blue, green, red, alpha] = from.cast::<[u8; 4]>().read();
                *pixel = [red, green, blue, alpha];
                from = from.add(4);
            }
        }
        count
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        let _ = unsafe { munmap(self.memory.as_ptr(), self.length) };
    }
}

#[derive(Default)]
pub struct Surface {
    /// Attached, but not committed yet. The inner `None` takes the picture away.
    attached: Option<Option<WlBuffer>>,
    damage: Option<Area>,
    /// Held until the next one replaces it, to draw from again.
    buffer: Option<WlBuffer>,
    configured: bool,
}

fn data(buffer: &Option<WlBuffer>) -> Option<&Buffer> {
    let Inert(buffer) = buffer.as_ref()?.data()?;
    Some(buffer)
}

impl Surface {
    pub fn buffer(&self) -> Option<&Buffer> {
        data(&self.buffer)
    }
}

#[derive(Clone)]
pub struct Window {
    pub surface: WlSurface,
    xdg_surface: XdgSurface,
    toplevel: XdgToplevel,
}

impl Server {
    /// Ask a window to fill the screen. Activated, or Xwayland drops the input focus.
    pub(super) fn configure(&mut self, window: &Window) {
        let surface = self.surfaces.get(&window.surface.id());
        if !surface.is_some_and(|surface| surface.configured) {
            return;
        }
        let states = (xdg_toplevel::State::Activated as u32).to_ne_bytes();
        let (width, height) = self.size;
        window.toplevel.configure(width, height, states.to_vec());
        window.xdg_surface.configure(self.serial());
    }

    fn commit(&mut self, id: &WlSurface) {
        let is_cursor = matches!(&self.cursor, Some((cursor, _)) if cursor == id);
        if is_cursor {
            self.damage_cursor();
        }
        let Some(surface) = self.surfaces.get_mut(&id.id()) else {
            return;
        };
        let mut damage = surface.damage.take();
        let mut unmapped = false;
        if let Some(new) = surface.attached.take() {
            let size = |buffer| data(buffer).map(|buffer| (buffer.width, buffer.height));
            if size(&new) != size(&surface.buffer) {
                damage = Some(EVERYTHING);
            }
            unmapped = new.is_none() && surface.buffer.is_some();
            if new != surface.buffer {
                if let Some(old) = std::mem::replace(&mut surface.buffer, new) {
                    old.release();
                }
            }
        }
        surface.configured &= !unmapped;
        let window = self.windows.iter().find(|window| window.surface == *id);
        if let Some(window) = window.cloned() {
            // wlroots waits until its first commit is answered, and so for the first after an unmap.
            let first = surface.buffer.is_none() && !unmapped && !surface.configured;
            if first {
                surface.configured = true;
                self.configure(&window);
            }
        }
        if is_cursor {
            self.damage_cursor();
        } else if self.focus.as_ref() == Some(id) {
            if let Some(damage) = damage {
                add_area(&mut self.damage, damage);
            }
        }
        self.refocus();
    }
}

impl Dispatch<WlCompositor, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &WlCompositor,
        request: wl_compositor::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_compositor::Request::CreateSurface { id } => {
                let surface = init.init(id, ());
                server.surfaces.insert(surface.id(), Surface::default());
            }
            wl_compositor::Request::CreateRegion { id } => {
                init.init(id, Inert(()));
            }
            _ => {}
        }
    }
}

impl Dispatch<WlSurface, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        resource: &WlSurface,
        request: wl_surface::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let Some(surface) = server.surfaces.get_mut(&resource.id()) else {
            return;
        };
        match request {
            wl_surface::Request::Attach { buffer, .. } => surface.attached = Some(buffer),
            // Our surfaces have no scale, so both count pixels.
            wl_surface::Request::Damage {
                x,
                y,
                width,
                height,
            }
            | wl_surface::Request::DamageBuffer {
                x,
                y,
                width,
                height,
            } => add_area(
                &mut surface.damage,
                [x, y, x.saturating_add(width), y.saturating_add(height)],
            ),
            wl_surface::Request::Frame { callback } => {
                server.callbacks.push(init.init(callback, Inert(())));
            }
            wl_surface::Request::Commit => server.commit(resource),
            _ => {}
        }
    }

    fn destroyed(server: &mut Self, _: ClientId, surface: &WlSurface, _: &()) {
        server.damage_cursor();
        server.cursor.take_if(|(cursor, _)| cursor == surface);
        let state = server.surfaces.remove(&surface.id());
        if let Some(buffer) = state.and_then(|state| state.buffer) {
            buffer.release();
        }
        server.windows.retain(|window| window.surface != *surface);
        if server.focus.take_if(|focus| focus == surface).is_some() {
            server.redraw();
        }
        server.refocus();
    }
}

impl GlobalDispatch<WlShm, ()> for Server {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlShm>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let shm = init.init(resource, ());
        shm.format(wl_shm::Format::Argb8888);
        shm.format(wl_shm::Format::Xrgb8888);
    }
}

impl Dispatch<WlShm, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlShm,
        request: wl_shm::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wl_shm::Request::CreatePool { id, fd, .. } = request {
            init.init(id, fd);
        }
    }
}

impl Dispatch<WlShmPool, OwnedFd> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        pool: &WlShmPool,
        request: wl_shm_pool::Request,
        file: &OwnedFd,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let wl_shm_pool::Request::CreateBuffer {
            id,
            offset,
            width,
            height,
            stride,
            format,
        } = request
        else {
            return;
        };
        use wl_shm::Format::{Argb8888, Xrgb8888};
        if !matches!(format, WEnum::Value(Argb8888 | Xrgb8888)) {
            pool.post_error(wl_shm::Error::InvalidFormat, "Unsupported format");
        } else if offset < 0 || width <= 0 || height <= 0 || (stride as i64) < width as i64 * 4 {
            pool.post_error(wl_shm::Error::InvalidStride, "Invalid buffer size");
        } else if let Some(buffer) = Buffer::map(file, offset, stride, width, height) {
            init.init(id, Inert(buffer));
        } else {
            pool.post_error(wl_shm::Error::InvalidFd, "The buffer is not in the file");
        }
    }
}

impl Dispatch<XdgWmBase, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &XdgWmBase,
        request: xdg_wm_base::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_wm_base::Request::GetXdgSurface { id, surface } => {
                init.init(id, surface);
            }
            xdg_wm_base::Request::CreatePositioner { id } => {
                init.init(id, Inert(()));
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgSurface, WlSurface> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        xdg_surface: &XdgSurface,
        request: xdg_surface::Request,
        surface: &WlSurface,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_surface::Request::GetToplevel { id } => server.windows.push(Window {
                surface: surface.clone(),
                xdg_surface: xdg_surface.clone(),
                toplevel: init.init(id, ()),
            }),
            // There is nothing but the desktop: a menu of its own closes at once.
            xdg_surface::Request::GetPopup { id, .. } => init.init(id, Inert(())).popup_done(),
            _ => {}
        }
    }
}

impl Dispatch<XdgToplevel, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        toplevel: &XdgToplevel,
        request: xdg_toplevel::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use xdg_toplevel::Request::{SetFullscreen, SetMaximized, UnsetFullscreen, UnsetMaximized};
        // These want an answer, even if it is the same as before.
        if let SetFullscreen { .. } | UnsetFullscreen | SetMaximized | UnsetMaximized = request {
            let window = server.windows.iter().find(|it| it.toplevel == *toplevel);
            if let Some(window) = window.cloned() {
                server.configure(&window);
            }
        }
    }

    fn destroyed(server: &mut Self, _: ClientId, toplevel: &XdgToplevel, _: &()) {
        server.windows.retain(|window| window.toplevel != *toplevel);
        server.refocus();
    }
}
