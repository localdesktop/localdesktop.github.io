//! Surfaces and what clients draw on them.

use std::{
    ffi::c_void,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    ptr::{null_mut, NonNull},
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::Instant,
};

use egui::{emath::TSTransform, pos2, vec2, Pos2, Rect, TextureId, Vec2};
use rustix::{
    event::{poll, PollFd, PollFlags},
    fs::{fstat, memfd_create, seek, MemfdFlags, SeekFrom},
    io::{pwrite, write},
    mm::{mmap, munmap, MapFlags, ProtFlags},
    time::{clock_gettime, ClockId},
};
use wayland_protocols::wp::{
    fractional_scale::v1::server::wp_fractional_scale_v1::WpFractionalScaleV1,
    presentation_time::server::{
        wp_presentation::{self, WpPresentation},
        wp_presentation_feedback::{Kind, WpPresentationFeedback},
    },
    single_pixel_buffer::v1::server::wp_single_pixel_buffer_manager_v1::{
        self, WpSinglePixelBufferManagerV1,
    },
};
use wayland_server::{
    backend::{ClientId, ObjectId},
    protocol::{
        wl_buffer::WlBuffer,
        wl_callback::WlCallback,
        wl_compositor::{self, WlCompositor},
        wl_region::{self, WlRegion},
        wl_shm::{self, WlShm},
        wl_shm_pool::{self, WlShmPool},
        wl_subcompositor::{self, WlSubcompositor},
        wl_subsurface::{self, WlSubsurface},
        wl_surface::{self, WlSurface},
    },
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use super::{dmabuf::sync, Inert, Server};
use crate::android::desktop::{
    dbus::menus::Source,
    render::{Image, Rows},
    windows::WindowId,
};

/// Left, top, right and bottom, in the pixels of a buffer.
pub type Area = [i32; 4];

/// Nanoseconds between two frames.
const REFRESH: u32 = 1_000_000_000 / 60;

/// Rectangles to add to a region or to cut out of it, one after the other.
type Region = Vec<(bool, Rect)>;

/// Pixels a client drew, in memory it shares with us.
pub struct Buffer {
    file: Arc<OwnedFd>,
    memory: NonNull<c_void>,
    length: usize,
    offset: usize,
    /// Pixels from one row to the next.
    pub stride: i32,
    pub width: i32,
    pub height: i32,
    pub opaque: bool,
    /// The GPU draws it: it may not be done yet.
    is_drawn: bool,
    /// The same memory for our GPU, if it can read it.
    pub image: OnceLock<Option<Image>>,
}

unsafe impl Send for Buffer {}
unsafe impl Sync for Buffer {}

impl Buffer {
    pub fn of(buffer: &WlBuffer) -> Option<&Self> {
        buffer.data::<Inert<Self>>().map(|Inert(it)| it)
    }

    /// With 4 bytes per pixel. `None` if the file doesn't have that many.
    pub(super) fn map(
        file: &Arc<OwnedFd>,
        offset: i32,
        stride: i32,
        (width, height): (i32, i32),
        opaque: bool,
        is_drawn: bool,
    ) -> Option<Self> {
        if offset < 0 || width <= 0 || height <= 0 || (stride as i64) < width as i64 * 4 {
            return None;
        }
        let offset = offset as usize;
        let length = offset + stride as usize * height as usize;
        let (read, shared) = (ProtFlags::READ, MapFlags::SHARED);
        let memory = unsafe { mmap(null_mut(), length, read, shared, file, 0) };
        let buffer = Self {
            file: file.clone(),
            memory: NonNull::new(memory.ok()?)?,
            length,
            offset,
            stride: stride / 4,
            width,
            height,
            opaque,
            is_drawn,
            image: OnceLock::new(),
        };
        buffer.is_whole().then_some(buffer)
    }

    /// Clients can shrink their files at any time, and reading what is gone would crash us. The
    /// memory of a GPU stays, and some versions of Linux only tell its size like this.
    fn is_whole(&self) -> bool {
        let size = if self.is_drawn {
            seek(&self.file, SeekFrom::End(0)).ok()
        } else {
            fstat(&self.file).ok().map(|it| it.st_size as u64)
        };
        size.is_some_and(|it| it >= self.length as u64)
    }

    /// What the GPU draws to.
    pub fn memory(&self) -> Option<&Arc<OwnedFd>> {
        (self.is_drawn && self.offset == 0 && self.is_whole()).then_some(&self.file)
    }

    /// Read its pixels, if they are there.
    pub fn read<T>(&self, read: impl FnOnce(&[u8]) -> T) -> Option<T> {
        if !self.is_whole() {
            return None;
        }
        if self.is_drawn {
            sync(&self.file, true);
        }
        let memory = self.memory.as_ptr().cast::<u8>();
        let length = self.length - self.offset;
        let result = read(unsafe { std::slice::from_raw_parts(memory.add(self.offset), length) });
        if self.is_drawn {
            sync(&self.file, false);
        }
        Some(result)
    }

    /// Draw to it for the client, blue first.
    pub(super) fn write(&self, picture: Rows) {
        for (index, row) in picture.iter().enumerate() {
            let row = row.iter().map(|it| [it.b(), it.g(), it.r(), 255]);
            let start = self.offset + index * self.stride as usize * 4;
            let _ = pwrite(
                &self.file,
                row.collect::<Vec<_>>().as_flattened(),
                start as u64,
            );
        }
    }

    /// The GPU still draws it: what tells when it is done.
    fn unfinished(&self) -> Option<BorrowedFd<'_>> {
        let mut done = [PollFd::new(&self.file, PollFlags::IN)];
        (self.is_drawn && poll(&mut done, 0) == Ok(0)).then(|| self.file.as_fd())
    }

    pub(super) fn of_pixel(pixel: [u8; 4]) -> Option<Self> {
        let file = memfd_create("pixel", MemfdFlags::CLOEXEC).ok()?;
        write(&file, &pixel).ok()?;
        Self::map(&Arc::new(file), 0, 4, (1, 1), false, false)
    }

    /// As far as a few of its pixels tell: all of them would take too long.
    pub(super) fn is_black(&self) -> bool {
        self.read(|bytes| {
            let mut pixels = bytes.chunks_exact(4).step_by(101);
            pixels.all(|pixel| pixel[..3] == [0; 3])
        })
        .unwrap_or(true)
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        let _ = unsafe { munmap(self.memory.as_ptr(), self.length) };
    }
}

/// Tells a client that the screen shows what it drew.
enum Callback {
    Frame(WlCallback),
    Presented(WpPresentationFeedback),
}

/// What a client asks for, until it commits it.
#[derive(Default)]
pub struct Changes {
    /// The inner `None` takes the picture away.
    buffer: Option<Option<WlBuffer>>,
    offset: Vec2,
    damage: Vec<Area>,
    /// In points instead of the buffer's pixels.
    surface_damage: Vec<Rect>,
    callbacks: Vec<Callback>,
    input: Option<Option<Region>>,
    scale: Option<i32>,
    pub(super) source: Option<Option<Rect>>,
    pub(super) size: Option<Option<Vec2>>,
    pub(super) geometry: Option<Rect>,
    pub(super) xdg_configured: Option<u32>,
    stack: Option<Vec<(WlSurface, Vec2)>>,
}

impl Changes {
    fn add(&mut self, newer: Self) {
        if newer.buffer.is_some() {
            let old = std::mem::replace(&mut self.buffer, newer.buffer);
            if let Some(unused) = old.filter(|it| Some(it) != self.buffer.as_ref()).flatten() {
                unused.release();
            }
        }
        self.offset += newer.offset;
        self.damage.extend(newer.damage);
        self.surface_damage.extend(newer.surface_damage);
        self.callbacks.extend(newer.callbacks);
        self.input = newer.input.or(self.input.take());
        self.scale = newer.scale.or(self.scale);
        self.source = newer.source.or(self.source);
        self.size = newer.size.or(self.size);
        self.geometry = newer.geometry.or(self.geometry);
        self.xdg_configured = newer.xdg_configured.or(self.xdg_configured);
        self.stack = newer.stack.or(self.stack.take());
    }
}

#[derive(Clone, Default)]
pub enum Role {
    #[default]
    None,
    Window(WindowId),
    Popup,
    /// `synced` ones change together with their parent.
    Child {
        parent: WlSurface,
        synced: bool,
    },
}

/// A surface's pixels on the GPU.
#[derive(Clone, Copy, PartialEq)]
pub struct Picture {
    pub texture: TextureId,
    pub size: (i32, i32),
    pub opaque: bool,
    /// The memory is the client's.
    pub is_shared: bool,
}

pub struct Surface {
    pub id: WlSurface,
    pub(super) pending: Changes,
    /// What a synced child committed, until its parent commits.
    committed: Changes,
    pub(super) role: Role,
    /// Committed, but not on the GPU yet. Given back to the client once it is.
    pub buffer: Option<WlBuffer>,
    /// What of it is new.
    pub damage: Vec<Area>,
    pub picture: Option<Picture>,
    /// The buffer that the picture shares its memory with.
    pub shown: Option<WlBuffer>,
    /// How far it moved from where it was put, if nothing else decides that.
    pub offset: Vec2,
    pub(super) pixels: (i32, i32),
    scale: i32,
    source: Option<Rect>,
    wanted_size: Option<Vec2>,
    /// In points.
    pub size: Vec2,
    /// The part of it that counts as the window, without its shadow.
    pub(super) geometry: Option<Rect>,
    /// `None` is all of it.
    input: Option<Region>,
    /// Itself and its children, bottom to top, with their offsets.
    stack: Vec<(WlSurface, Vec2)>,
    callbacks: Vec<Callback>,
    pub(super) fractional_scale: Option<WpFractionalScaleV1>,
    /// Once it asked how large to be: the last of our answers it has drawn for.
    pub(super) xdg_configured: Option<u32>,
    /// It wants a title bar from us.
    pub decorated: bool,
    /// The screen its client was told it is on.
    pub(super) on: Option<i32>,
    /// Where its app tells the menus of this window.
    pub menus: Option<Source>,
}

impl Surface {
    fn new(surface: &WlSurface) -> Self {
        Self {
            id: surface.clone(),
            pending: Changes::default(),
            committed: Changes::default(),
            role: Role::None,
            buffer: None,
            damage: Vec::new(),
            picture: None,
            shown: None,
            offset: Vec2::ZERO,
            pixels: (0, 0),
            scale: 1,
            source: None,
            wanted_size: None,
            size: Vec2::ZERO,
            geometry: None,
            input: None,
            stack: vec![(surface.clone(), Vec2::ZERO)],
            callbacks: Vec::new(),
            fractional_scale: None,
            xdg_configured: None,
            decorated: false,
            on: None,
            menus: None,
        }
    }

    pub fn has_pixels(&self) -> bool {
        self.pixels != (0, 0)
    }

    pub(super) fn fills(&self, window: Vec2) -> bool {
        (self.size - window).abs().max_elem() < 1.0
    }

    /// The part of the buffer that is shown, in the client's scale.
    fn source(&self) -> Rect {
        let (width, height) = self.pixels;
        let all = vec2(width as f32, height as f32) / self.scale as f32;
        self.source.unwrap_or(Rect::from_min_size(Pos2::ZERO, all))
    }

    /// The same for the GPU, from 0 to 1.
    pub fn uv(&self) -> Rect {
        let (width, height) = self.pixels;
        let all = vec2(width.max(1) as f32, height.max(1) as f32) / self.scale as f32;
        let source = self.source();
        Rect::from_min_max(
            (source.min.to_vec2() / all).to_pos2(),
            (source.max.to_vec2() / all).to_pos2(),
        )
    }

    fn takes_input_at(&self, at: Pos2) -> bool {
        let inside = |region: &Region| {
            let hit = region.iter().rev().find(|(_, rect)| rect.contains(at));
            hit.is_some_and(|(added, _)| *added)
        };
        Rect::from_min_size(Pos2::ZERO, self.size).contains(at)
            && self.input.as_ref().is_none_or(inside)
    }

    /// Returns whether its size or place changed.
    fn apply(&mut self) -> bool {
        let new = std::mem::take(&mut self.committed);
        let before = (self.size, self.geometry, self.pixels);
        self.scale = new.scale.unwrap_or(self.scale);
        self.source = new.source.unwrap_or(self.source);
        self.wanted_size = new.size.unwrap_or(self.wanted_size);
        self.geometry = new.geometry.or(self.geometry);
        self.xdg_configured = new.xdg_configured.or(self.xdg_configured);
        self.input = new.input.unwrap_or(self.input.take());
        self.callbacks.extend(new.callbacks);
        self.offset += new.offset;
        let restacked = new.stack.is_some();
        self.stack = new.stack.unwrap_or(std::mem::take(&mut self.stack));

        if let Some(buffer) = new.buffer {
            let pixels = buffer.as_ref().and_then(Buffer::of);
            self.pixels = pixels.map_or((0, 0), |it| (it.width, it.height));
            if buffer != self.buffer {
                if let Some(unused) = std::mem::replace(&mut self.buffer, buffer) {
                    unused.release();
                }
            }
        }
        let source = self.source();
        self.size = self.wanted_size.unwrap_or(source.size());

        self.damage.extend(new.damage);
        let scale = self.scale as f32;
        let stretch = source.size() / self.size.max(vec2(1.0, 1.0));
        for area in new.surface_damage {
            let pixel = |at: Pos2| (source.min + at.to_vec2() * stretch) * scale;
            let (min, max) = (pixel(area.min).floor(), pixel(area.max).ceil());
            self.damage
                .push([min.x as i32, min.y as i32, max.x as i32, max.y as i32]);
        }
        merge(&mut self.damage);
        restacked || before != (self.size, self.geometry, self.pixels)
    }
}

impl Server {
    fn is_synced(&self, surface: &WlSurface) -> bool {
        match self.surfaces.get(&surface.id()).map(|it| &it.role) {
            Some(Role::Child { parent, synced }) => *synced || self.is_synced(parent),
            _ => false,
        }
    }

    fn commit(&mut self, id: &WlSurface) {
        let Some(surface) = self.surfaces.get_mut(&id.id()) else {
            return;
        };
        let new = std::mem::take(&mut surface.pending);
        surface.committed.add(new);
        if !self.is_synced(id) {
            self.apply(id);
        }
    }

    fn apply(&mut self, id: &WlSurface) {
        let Some(surface) = self.surfaces.get_mut(&id.id()) else {
            return;
        };
        let had_pixels = surface.has_pixels();
        let moved = surface.apply();
        let has_pixels = surface.has_pixels();
        self.stale_layout |= moved;
        if moved || surface.buffer.is_some() {
            self.changed_at = Instant::now();
        }
        self.new_callbacks |= !surface.callbacks.is_empty();
        let children = surface.stack.clone();
        let role = surface.role.clone();
        for (child, _) in &children {
            if child != id && self.is_synced(child) {
                self.apply(child);
            }
        }
        if has_pixels && !had_pixels {
            self.announce_screen(id);
        }
        match role {
            Role::Window(window) => self.commit_window(window),
            Role::Popup => self.commit_popup(id),
            Role::Child { .. } | Role::None => {}
        }
    }

    /// Visit a surface and its children, bottom to top, with the place of each.
    pub fn visit(
        &self,
        root: &WlSurface,
        place: TSTransform,
        visit: &mut impl FnMut(&WlSurface, &Surface, TSTransform),
    ) {
        let Some(surface) = self.surfaces.get(&root.id()) else {
            return;
        };
        for (child, offset) in &surface.stack {
            if child != root {
                self.visit(child, place * TSTransform::from_translation(*offset), visit);
            } else if surface.has_pixels() {
                visit(root, surface, place);
            }
        }
    }

    /// The one of a window or popup that takes the pointer there, and where it is.
    pub fn surface_at(&self, root: &WlSurface, at: Pos2) -> Option<(WlSurface, TSTransform)> {
        let mut found = None;
        self.visit(root, self.to_screen(root)?, &mut |id, surface, place| {
            if surface.takes_input_at(place.inverse() * at) {
                found = Some((id.clone(), place));
            }
        });
        found
    }

    /// The surface it belongs to in the end, of a window or a popup.
    pub fn root(&self, surface: &WlSurface) -> WlSurface {
        match self.surfaces.get(&surface.id()).map(|it| &it.role) {
            Some(Role::Child { parent, .. }) => self.root(parent),
            _ => surface.clone(),
        }
    }

    /// Whose pictures can go to the GPU. A window that still draws at its new size keeps its old
    /// ones until then. `wait` gets what tells when another one is finished.
    pub fn new_pictures(&self, mut wait: impl FnMut(BorrowedFd)) -> Vec<ObjectId> {
        let is_ready = |surface: &WlSurface| {
            let window = self.window_of_surface(surface);
            let window = window.and_then(|it| self.find(it));
            window.is_none_or(|it| self.waits_until(it).is_none())
        };
        let drawn = self.surfaces.iter().filter(|(_, it)| it.buffer.is_some());
        let ready = drawn.filter(|(_, it)| is_ready(&it.id)).filter(|(_, it)| {
            let buffer = it.buffer.as_ref().and_then(Buffer::of);
            let unfinished = buffer.and_then(Buffer::unfinished);
            unfinished.map(&mut wait).is_none()
        });
        ready.map(|(id, _)| id.clone()).collect()
    }

    /// Their pictures are gone from the GPU. Apps draw everything again when the scale changes.
    pub fn draw_again(&mut self) {
        self.dropped_pictures.clear();
        for surface in self.surfaces.values_mut() {
            surface.picture = None;
        }
        for by in [1.0, -1.0] {
            self.screens.iter_mut().for_each(|it| it.scale += by);
            self.announce_screens();
        }
        self.stale_layout = true;
    }

    /// The screen shows what they drew: these surfaces may draw their next frame.
    pub fn frame_done(&mut self, shown: impl Fn(&Self, &WlSurface) -> bool) {
        let time = self.time();
        let now = clock_gettime(ClockId::Monotonic);
        let (high, low) = ((now.tv_sec >> 32) as u32, now.tv_sec as u32);
        self.new_callbacks = false;
        let ready: Vec<_> = self
            .surfaces
            .iter()
            .filter(|(_, surface)| !surface.callbacks.is_empty())
            .filter(|(_, surface)| shown(self, &surface.id))
            .map(|(id, _)| id.clone())
            .collect();
        for id in ready {
            if let Some(surface) = self.surfaces.get_mut(&id) {
                for callback in surface.callbacks.drain(..) {
                    match callback {
                        Callback::Frame(it) => it.done(time),
                        Callback::Presented(it) => {
                            let nanos = now.tv_nsec as u32;
                            it.presented(high, low, nanos, REFRESH, 0, 0, Kind::empty());
                        }
                    }
                }
            }
        }
    }

    pub fn awaits_frame(&self) -> bool {
        self.surfaces.values().any(|it| !it.callbacks.is_empty())
    }

    /// Change the order or places of a parent's children, once it commits.
    fn restack(&mut self, child: &WlSurface, change: impl FnOnce(&mut Vec<(WlSurface, Vec2)>)) {
        let Some(Role::Child { parent, .. }) = self.surfaces.get(&child.id()).map(|it| &it.role)
        else {
            return;
        };
        let parent = parent.id();
        if let Some(parent) = self.surfaces.get_mut(&parent) {
            let latest = parent.committed.stack.as_ref().unwrap_or(&parent.stack);
            change(parent.pending.stack.get_or_insert_with(|| latest.clone()));
        }
    }

    /// Whether the surface could take it: it can only have one at a time.
    pub(super) fn set_role(&mut self, surface: &WlSurface, role: Role) -> bool {
        let Some(state) = self.surfaces.get_mut(&surface.id()) else {
            return true;
        };
        let free = matches!(state.role, Role::None);
        if free {
            state.role = role;
            self.announce_scale(surface);
        }
        free
    }

    /// What it was used for is gone. It can be used for something else now.
    pub(super) fn end_role(&mut self, surface: &WlSurface) {
        if let Some(state) = self.surfaces.get_mut(&surface.id()) {
            state.role = Role::None;
            state.xdg_configured = None;
            state.geometry = None;
        }
    }

    fn set_synced(&mut self, child: &WlSurface, value: bool) {
        if let Some(surface) = self.surfaces.get_mut(&child.id()) {
            if let Role::Child { synced, .. } = &mut surface.role {
                *synced = value;
            }
        }
    }

    /// It keeps its own stack, for when it is used again: Firefox does that with its menus.
    fn forget_child(&mut self, child: &WlSurface) {
        for surface in self.surfaces.values_mut().filter(|it| it.id != *child) {
            let stacks = [&mut surface.pending.stack, &mut surface.committed.stack];
            for stack in stacks.into_iter().flatten().chain([&mut surface.stack]) {
                stack.retain(|(it, _)| it != child);
            }
        }
        self.stale_layout = true;
    }
}

/// Many small areas cost more than one that covers them all.
fn merge(areas: &mut Vec<Area>) {
    if areas.len() > 8 {
        let all = areas.drain(..).reduce(|all, new| {
            [
                all[0].min(new[0]),
                all[1].min(new[1]),
                all[2].max(new[2]),
                all[3].max(new[3]),
            ]
        });
        areas.extend(all);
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
                let id = init.init(id, ());
                server.surfaces.insert(id.id(), Surface::new(&id));
                server.announce_scale(&id);
            }
            wl_compositor::Request::CreateRegion { id } => {
                init.init(id, Mutex::new(Region::new()));
            }
            _ => {}
        }
    }
}

impl Dispatch<WlRegion, Mutex<Region>> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlRegion,
        request: wl_region::Request,
        region: &Mutex<Region>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let (added, x, y, width, height) = match request {
            wl_region::Request::Add {
                x,
                y,
                width,
                height,
            } => (true, x, y, width, height),
            wl_region::Request::Subtract {
                x,
                y,
                width,
                height,
            } => (false, x, y, width, height),
            _ => return,
        };
        region
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((added, rect(x, y, width, height)));
    }
}

pub(super) fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect::from_min_size(pos2(x as f32, y as f32), vec2(width as f32, height as f32))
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
        let new = &mut surface.pending;
        match request {
            wl_surface::Request::Attach { buffer, x, y } => {
                new.buffer = Some(buffer);
                new.offset += vec2(x as f32, y as f32);
            }
            wl_surface::Request::Offset { x, y } => new.offset += vec2(x as f32, y as f32),
            wl_surface::Request::Damage {
                x,
                y,
                width,
                height,
            } => new.surface_damage.push(rect(x, y, width, height)),
            wl_surface::Request::DamageBuffer {
                x,
                y,
                width,
                height,
            } => new
                .damage
                .push([x, y, x.saturating_add(width), y.saturating_add(height)]),
            wl_surface::Request::Frame { callback } => {
                new.callbacks
                    .push(Callback::Frame(init.init(callback, Inert(()))));
            }
            wl_surface::Request::SetInputRegion { region } => {
                let region = region.as_ref().and_then(|it| it.data::<Mutex<Region>>());
                new.input = Some(region.map(|region| {
                    let region = region.lock().unwrap_or_else(PoisonError::into_inner);
                    region.clone()
                }));
            }
            wl_surface::Request::SetBufferScale { scale } => new.scale = Some(scale.max(1)),
            wl_surface::Request::Commit => server.commit(resource),
            _ => {}
        }
    }

    fn destroyed(server: &mut Self, _: ClientId, surface: &WlSurface, _: &()) {
        server.forget_child(surface);
        server.forget_pointer(surface);
        if let Some(state) = server.surfaces.remove(&surface.id()) {
            for buffer in state.buffer.into_iter().chain(state.shown) {
                buffer.release();
            }
            server
                .dropped_pictures
                .extend(state.picture.map(|it| it.texture));
        }
    }
}

impl Dispatch<WlSubcompositor, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        compositor: &WlSubcompositor,
        request: wl_subcompositor::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wl_subcompositor::Request::GetSubsurface {
            id,
            surface,
            parent,
        } = request
        {
            if server.root(&parent) == surface {
                let error = wl_subcompositor::Error::BadParent;
                return compositor.post_error(error, "It would be its own parent");
            }
            let role = Role::Child {
                parent,
                synced: true,
            };
            if !server.set_role(&surface, role) {
                let error = wl_subcompositor::Error::BadSurface;
                return compositor.post_error(error, "The surface is used already");
            }
            server.restack(&surface, |stack| stack.push((surface.clone(), Vec2::ZERO)));
            init.init(id, surface);
        }
    }
}

impl Dispatch<WlSubsurface, WlSurface> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &WlSubsurface,
        request: wl_subsurface::Request,
        surface: &WlSurface,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mut place = |sibling: &WlSurface, above: usize| {
            server.restack(surface, |stack| {
                let Some(from) = stack.iter().position(|(it, _)| it == surface) else {
                    return;
                };
                let moved = stack.remove(from);
                let to = stack.iter().position(|(it, _)| it == sibling);
                stack.insert(to.map_or(from, |to| to + above), moved);
            });
        };
        match request {
            wl_subsurface::Request::SetPosition { x, y } => server.restack(surface, |stack| {
                if let Some((_, offset)) = stack.iter_mut().find(|(it, _)| it == surface) {
                    *offset = vec2(x as f32, y as f32);
                }
            }),
            wl_subsurface::Request::PlaceAbove { sibling } => place(&sibling, 1),
            wl_subsurface::Request::PlaceBelow { sibling } => place(&sibling, 0),
            wl_subsurface::Request::SetSync => server.set_synced(surface, true),
            wl_subsurface::Request::SetDesync => {
                server.set_synced(surface, false);
                if !server.is_synced(surface) {
                    server.apply(surface);
                }
            }
            _ => {}
        }
    }

    fn destroyed(server: &mut Self, _: ClientId, _: &WlSubsurface, surface: &WlSurface) {
        server.forget_child(surface);
        server.end_role(surface);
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
            init.init(id, Arc::new(fd));
        }
    }
}

impl Dispatch<WlShmPool, Arc<OwnedFd>> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        pool: &WlShmPool,
        request: wl_shm_pool::Request,
        file: &Arc<OwnedFd>,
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
        let opaque = match format {
            WEnum::Value(Argb8888) => false,
            WEnum::Value(Xrgb8888) => true,
            _ => return pool.post_error(wl_shm::Error::InvalidFormat, "Unsupported format"),
        };
        match Buffer::map(file, offset, stride, (width, height), opaque, false) {
            Some(buffer) => {
                init.init(id, Inert(buffer));
            }
            None => pool.post_error(
                wl_shm::Error::InvalidStride,
                "The buffer is not in the file",
            ),
        }
    }
}

impl Dispatch<WpSinglePixelBufferManagerV1, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        manager: &WpSinglePixelBufferManagerV1,
        request: wp_single_pixel_buffer_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use wp_single_pixel_buffer_manager_v1::Request::CreateU32RgbaBuffer;
        let CreateU32RgbaBuffer { id, r, g, b, a } = request else {
            return;
        };
        match Buffer::of_pixel([b, g, r, a].map(|part| (part >> 24) as u8)) {
            Some(buffer) => {
                init.init(id, Inert(buffer));
            }
            None => manager.post_error(0u32, "Out of memory"),
        }
    }
}

impl GlobalDispatch<WpPresentation, ()> for Server {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WpPresentation>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ()).clock_id(ClockId::Monotonic as u32);
    }
}

impl Dispatch<WpPresentation, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &WpPresentation,
        request: wp_presentation::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wp_presentation::Request::Feedback { surface, callback } = request {
            let feedback = Callback::Presented(init.init(callback, Inert(())));
            if let Some(state) = server.surfaces.get_mut(&surface.id()) {
                state.pending.callbacks.push(feedback);
            }
        }
    }
}
