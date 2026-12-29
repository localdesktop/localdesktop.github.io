//! Draws the desktop with the GPU.

use std::{
    collections::HashMap,
    ffi::{c_char, c_void, CString},
    os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd},
    ptr::{null, null_mut},
    sync::Arc,
    thread::{self, JoinHandle},
    time::Instant,
};

use egui::{
    epaint::ImageDelta, ClippedPrimitive, Color32, ColorImage, Context, TextureId, TextureOptions,
    TexturesDelta,
};
use egui_glow::{
    glow::{self, HasContext, PixelPackData, PixelUnpackData},
    Painter,
};
use ndk::native_window::NativeWindow;
use rustix::event::{poll, PollFd, PollFlags};
use wayland_server::protocol::wl_buffer::WlBuffer;

use super::{
    gpu::{look_for_hint, share},
    server::{Area, Buffer, Picture, Screen, Surface},
};

type Egl = *mut c_void;

#[link(name = "EGL")]
extern "C" {
    fn eglGetDisplay(native: *mut c_void) -> Egl;
    fn eglInitialize(display: Egl, major: *mut i32, minor: *mut i32) -> u32;
    fn eglChooseConfig(
        display: Egl,
        attributes: *const i32,
        configs: *mut Egl,
        size: i32,
        count: *mut i32,
    ) -> u32;
    fn eglCreateContext(display: Egl, config: Egl, share: Egl, attributes: *const i32) -> Egl;
    fn eglCreateWindowSurface(
        display: Egl,
        config: Egl,
        window: *mut c_void,
        attributes: *const i32,
    ) -> Egl;
    fn eglDestroyContext(display: Egl, context: Egl) -> u32;
    fn eglCreatePbufferSurface(display: Egl, config: Egl, attributes: *const i32) -> Egl;
    fn eglDestroySurface(display: Egl, surface: Egl) -> u32;
    fn eglMakeCurrent(display: Egl, draw: Egl, read: Egl, context: Egl) -> u32;
    fn eglSwapBuffers(display: Egl, surface: Egl) -> u32;
    fn eglSwapInterval(display: Egl, interval: i32) -> u32;
    fn eglGetError() -> i32;
    fn eglGetProcAddress(name: *const c_char) -> *const c_void;
    fn eglCreateImageKHR(
        display: Egl,
        context: Egl,
        kind: u32,
        buffer: *const c_void,
        attributes: *const i32,
    ) -> Egl;
    fn eglDestroyImageKHR(display: Egl, image: Egl) -> u32;
    fn eglCreateSyncKHR(display: Egl, kind: u32, attributes: *const i32) -> Egl;
    fn eglDestroySyncKHR(display: Egl, sync: Egl) -> u32;
    fn eglDupNativeFenceFDANDROID(display: Egl, sync: Egl) -> i32;
}

#[link(name = "GLESv2")]
extern "C" {
    fn glEGLImageTargetTexture2DOES(target: u32, image: Egl);
}

const NONE: i32 = 0x3038;
const CONTEXT_LOST: i32 = 0x300e;

/// The texture of our own mouse pointers. egui counts its textures from 0.
pub const CURSOR: TextureId = TextureId::Managed(u64::MAX);

/// Memory of a client that our GPU can read.
pub struct Image {
    display: Egl,
    image: Egl,
}

impl Image {
    fn of(display: Egl, pixels: &Buffer) -> Option<Self> {
        const NATIVE_BUFFER: u32 = 0x3140;
        let size = (pixels.width, pixels.height);
        let image = share(pixels.memory()?, size, pixels.stride, |buffer| unsafe {
            eglCreateImageKHR(display, null_mut(), NATIVE_BUFFER, buffer, [NONE].as_ptr())
        })?;
        (!image.is_null()).then_some(Self { display, image })
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        unsafe { eglDestroyImageKHR(self.display, self.image) };
    }
}

/// A picture on its way back from the GPU: see `Renderer::shoot`.
pub struct Shot {
    size: [usize; 2],
    pixels: glow::Buffer,
    /// Tells when it is there. Without it, nothing does.
    done: Option<OwnedFd>,
}

/// A picture that is back, in memory of the GPU that any thread can read. It can be slow.
pub struct Rows {
    /// Null if there was no memory for it.
    start: *const Color32,
    size: [usize; 2],
}

unsafe impl Send for Rows {}

impl Rows {
    /// From the top. The GPU counts them from the bottom.
    pub fn iter(&self) -> impl Iterator<Item = &[Color32]> {
        let [width, height] = self.size;
        let rows = (0..height).rev().filter(|_| !self.start.is_null());
        rows.map(move |row| unsafe {
            std::slice::from_raw_parts(self.start.add(row * width), width)
        })
    }

    pub fn image(&self) -> ColorImage {
        let mut pixels = self.iter().collect::<Vec<_>>().concat();
        pixels.resize(self.size[0] * self.size[1], Color32::BLACK);
        ColorImage::new(self.size, pixels)
    }
}

type Develop = Box<dyn FnOnce(Rows) + Send>;

/// Whether the GPU still works on it.
fn is_pending(done: &OwnedFd) -> bool {
    poll(&mut [PollFd::new(done, PollFlags::IN)], 0) == Ok(0)
}

/// The window that shows a screen, which belongs to Android.
struct Target {
    screen: i32,
    window: NativeWindow,
    /// When it began to draw to it. It has to begin again if that changes, or the next frame may
    /// still have the old size.
    size: (i32, i32),
    surface: Egl,
    /// `Screen::mode` in the last frame, and when that was.
    painted: Option<((i32, i32, f32), Instant)>,
}

pub struct Renderer {
    display: Egl,
    config: Egl,
    context: Egl,
    /// One pixel, for the GPU to work without a window.
    spare: Egl,
    targets: Vec<Target>,
    /// The surface it draws to right now.
    current: Egl,
    painter: Painter,
    /// The buffers of clients that the GPU still reads, and what tells when it is done.
    in_use: Vec<(OwnedFd, WlBuffer)>,
    /// The pictures that the GPU still sends back, and what a thread does with them then.
    shots: Vec<(Shot, Develop)>,
    /// The pictures that threads read right now.
    readers: Vec<(glow::Buffer, JoinHandle<()>)>,
    /// What textures were made from, except for the one with the letters: egui has its picture.
    images: HashMap<TextureId, ImageDelta>,
    max_texture: i32,
    /// The GPU was reset, and what was on it is gone.
    is_lost: bool,
}

/// Make a context, for now to draw to this surface.
unsafe fn start(display: Egl, config: Egl, surface: Egl) -> Result<(Egl, Painter), String> {
    let version = [0x3098, 3, NONE];
    let context = eglCreateContext(display, config, null_mut(), version.as_ptr());
    if eglMakeCurrent(display, surface, surface, context) == 0 {
        return Err(format!("No GPU context: 0x{:x}", eglGetError()));
    }
    let gl = Arc::new(glow::Context::from_loader_function(|name| {
        CString::new(name).map_or(null(), |name| eglGetProcAddress(name.as_ptr()))
    }));
    let painter = Painter::new(gl, "", None, false).map_err(|error| error.to_string())?;
    Ok((context, painter))
}

impl Renderer {
    pub fn new() -> Result<Self, String> {
        let error = |what: &str| format!("{what} failed: 0x{:x}", unsafe { eglGetError() });
        unsafe {
            let display = eglGetDisplay(null_mut());
            if eglInitialize(display, null_mut(), null_mut()) == 0 {
                return Err(error("eglInitialize"));
            }
            #[rustfmt::skip]
            let wanted = [
                0x3024, 8, // EGL_RED_SIZE
                0x3023, 8, // EGL_GREEN_SIZE
                0x3022, 8, // EGL_BLUE_SIZE
                0x3021, 8, // EGL_ALPHA_SIZE
                0x3040, 0x40, // EGL_RENDERABLE_TYPE: OpenGL ES 3
                0x3033, 0x5, // EGL_SURFACE_TYPE: windows and pbuffers
                0x3142, 1, // EGL_RECORDABLE_ANDROID, for the video of the wireless display
                NONE,
            ];
            let (mut config, mut count) = (null_mut(), 0);
            eglChooseConfig(display, wanted.as_ptr(), &mut config, 1, &mut count);
            if count == 0 {
                return Err(error("eglChooseConfig"));
            }
            let size = [0x3057, 1, 0x3056, 1, NONE];
            let spare = eglCreatePbufferSurface(display, config, size.as_ptr());
            let (context, painter) = start(display, config, spare)?;
            look_for_hint(|| {
                painter.gl().clear(glow::COLOR_BUFFER_BIT);
                painter.gl().flush();
            });
            Ok(Self {
                display,
                config,
                context,
                spare,
                targets: Vec::new(),
                current: spare,
                max_texture: painter.gl().get_parameter_i32(glow::MAX_TEXTURE_SIZE),
                painter,
                in_use: Vec::new(),
                shots: Vec::new(),
                readers: Vec::new(),
                images: HashMap::new(),
                is_lost: false,
            })
        }
    }

    pub fn max_texture(&self) -> usize {
        self.max_texture as usize
    }

    /// Draw to these windows from now on, each with the id of its screen. Let go of all others,
    /// which Android is about to take away.
    pub fn show_on(&mut self, windows: &[(i32, NativeWindow)]) {
        let size = |it: &NativeWindow| (it.width(), it.height());
        let stays = |it: &Target| {
            let mut windows = windows.iter();
            windows
                .any(|(id, window)| (*id, window, size(window)) == (it.screen, &it.window, it.size))
        };
        let (kept, old) = self.targets.drain(..).partition(stays);
        self.targets = kept;
        for target in old {
            self.draw_to(self.spare);
            unsafe { eglDestroySurface(self.display, target.surface) };
        }
        for (screen, window) in windows {
            if self.targets.iter().any(|it| it.screen == *screen) {
                continue;
            }
            let native = window.ptr().as_ptr().cast();
            let surface = unsafe {
                eglCreateWindowSurface(self.display, self.config, native, [NONE].as_ptr())
            };
            if surface.is_null() {
                self.failed("Failed to draw to a window");
                continue;
            }
            self.targets.push(Target {
                screen: *screen,
                window: window.clone(),
                size: size(window),
                surface,
                painted: None,
            });
        }
        // Displays refresh at different times, and waiting for one after the other takes too long.
        let interval = (self.targets.len() == 1) as i32;
        for surface in self.targets.iter().map(|it| it.surface).collect::<Vec<_>>() {
            self.draw_to(surface);
            unsafe { eglSwapInterval(self.display, interval) };
        }
    }

    fn draw_to(&mut self, surface: Egl) {
        if self.current == surface {
            return;
        }
        self.current = surface;
        if unsafe { eglMakeCurrent(self.display, surface, surface, self.context) } == 0 {
            self.failed("Failed to draw to a window");
        }
    }

    fn failed(&mut self, what: &str) {
        let error = unsafe { eglGetError() };
        log::warn!("{what}: 0x{error:x}");
        self.is_lost |= error == CONTEXT_LOST;
    }

    /// Start over if the GPU was reset. Returns whether it was, which the pictures of clients
    /// don't survive.
    pub fn recover(&mut self, ctx: &Context) -> bool {
        if !std::mem::take(&mut self.is_lost) {
            return false;
        }
        for (_, reader) in self.readers.drain(..) {
            let _ = reader.join();
        }
        for (shot, develop) in self.shots.drain(..) {
            develop(Rows {
                start: null(),
                size: shot.size,
            });
        }
        self.painter.destroy();
        self.current = self.spare;
        (self.context, self.painter) = unsafe {
            eglDestroyContext(self.display, self.context);
            start(self.display, self.config, self.spare).expect("Failed to start the GPU again")
        };
        self.load(TextureId::default(), &ctx.fonts(|it| it.image()));
        for (id, image) in &self.images {
            self.painter.set_texture(*id, image);
        }
        true
    }

    pub fn is_showing(&self) -> bool {
        !self.targets.is_empty()
    }

    fn target(&self, screen: i32) -> Option<&Target> {
        self.targets.iter().find(|it| it.screen == screen)
    }

    /// Whether it still draws to the window at that size.
    pub fn fits(&self, screen: i32, window: &NativeWindow) -> bool {
        let size = self.target(screen).map(|it| it.size);
        size == Some((window.width(), window.height()))
    }

    /// The last frame of a screen: see `Target`.
    pub fn painted(&self, screen: i32) -> Option<((i32, i32, f32), Instant)> {
        self.target(screen)?.painted
    }

    pub fn update_textures(&mut self, new: &mut TexturesDelta) {
        for (id, changes) in new.set.drain() {
            for change in changes {
                self.set(id, change);
            }
        }
    }

    fn set(&mut self, id: TextureId, change: ImageDelta) {
        self.painter.set_texture(id, &change);
        if id != TextureId::default() {
            self.images.insert(id, change);
        }
    }

    pub fn load(&mut self, id: TextureId, image: &ColorImage) {
        self.set(id, ImageDelta::full(image.clone(), TextureOptions::LINEAR));
    }

    /// Draw something and then `top` where nobody sees it, and have the GPU send it back. It
    /// doesn't wait for that. The size is in pixels.
    pub fn shoot(
        &mut self,
        shapes: &[ClippedPrimitive],
        top: Option<ClippedPrimitive>,
        size: [u32; 2],
        scale: f32,
    ) -> Shot {
        const FULL: &str = "Out of GPU memory";
        let gl = self.painter.gl().clone();
        let [width, height] = size.map(|it| it as i32);
        let pixels = unsafe {
            let frame = gl.create_framebuffer().expect(FULL);
            let canvas = gl.create_renderbuffer().expect(FULL);
            let pixels = gl.create_buffer().expect(FULL);
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(canvas));
            gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, width, height);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(frame));
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::RENDERBUFFER,
                Some(canvas),
            );
            self.painter.clear(size, [0.0; 4]);
            self.painter.paint_primitives(size, scale, shapes);
            self.painter.paint_primitives(size, scale, top.as_slice());
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(pixels));
            gl.buffer_data_size(
                glow::PIXEL_PACK_BUFFER,
                width * height * 4,
                glow::STREAM_READ,
            );
            let into = PixelPackData::BufferOffset(0);
            gl.read_pixels(0, 0, width, height, glow::RGBA, glow::UNSIGNED_BYTE, into);
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.delete_framebuffer(frame);
            gl.delete_renderbuffer(canvas);
            pixels
        };
        Shot {
            size: [width as usize, height as usize],
            pixels,
            done: self.fence(),
        }
    }

    /// The picture. This waits for the GPU.
    pub fn develop_now(&self, shot: Shot) -> ColorImage {
        let image = self.rows(&shot).image();
        self.forget(shot.pixels);
        image
    }

    /// Have a thread do this with the picture once the GPU is done.
    pub fn develop(&mut self, shot: Shot, develop: impl FnOnce(Rows) + Send + 'static) {
        self.shots.push((shot, Box::new(develop)));
    }

    /// `wait` gets what tells when the GPU is done with a picture.
    pub fn develop_shots(&mut self, mut wait: impl FnMut(BorrowedFd)) {
        let readers = std::mem::take(&mut self.readers).into_iter();
        let (read, readers) = readers.partition(|(_, it)| it.is_finished());
        self.readers = readers;
        for (pixels, _) in read {
            self.forget(pixels);
        }
        for (shot, develop) in std::mem::take(&mut self.shots) {
            if let Some(done) = shot.done.as_ref().filter(|it| is_pending(it)) {
                wait(done.as_fd());
                self.shots.push((shot, develop));
            } else {
                let rows = self.rows(&shot);
                let reader = thread::spawn(move || develop(rows));
                self.readers.push((shot.pixels, reader));
            }
        }
    }

    /// They can be read until `forget`.
    fn rows(&self, shot: &Shot) -> Rows {
        let (gl, kind) = (self.painter.gl(), glow::PIXEL_PACK_BUFFER);
        let length = shot.size[0] * shot.size[1] * 4;
        let start = unsafe {
            gl.bind_buffer(kind, Some(shot.pixels));
            let start = gl.map_buffer_range(kind, 0, length as i32, glow::MAP_READ_BIT);
            gl.bind_buffer(kind, None);
            start
        };
        Rows {
            start: start.cast(),
            size: shot.size,
        }
    }

    fn forget(&self, pixels: glow::Buffer) {
        // That also takes it out of our memory.
        unsafe { self.painter.gl().delete_buffer(pixels) };
    }

    pub fn free_textures(&mut self, old: impl IntoIterator<Item = TextureId>) {
        for id in old {
            self.painter.free_texture(id);
            self.images.remove(&id);
        }
    }

    /// Positions are relative to the corner of the screen. `top` is on top of the shapes.
    /// The topmost pixels, this many, stay black.
    pub fn paint(
        &mut self,
        screen: &Screen,
        above: i32,
        shapes: &[ClippedPrimitive],
        top: Option<ClippedPrimitive>,
    ) {
        let mut targets = self.targets.iter_mut();
        let Some(target) = targets.find(|it| it.screen == screen.id) else {
            return;
        };
        target.painted = Some((screen.mode(), Instant::now()));
        let (surface, size) = (target.surface, target.size);
        let size = [size.0 as u32, size.1 as u32];
        self.draw_to(surface);
        self.painter.clear(size, [0.0, 0.0, 0.0, 1.0]);
        let size = [size[0], size[1].saturating_sub(above as u32)];
        self.painter.paint_primitives(size, screen.scale, shapes);
        self.painter
            .paint_primitives(size, screen.scale, top.as_slice());
        if unsafe { eglSwapBuffers(self.display, surface) } == 0 {
            self.failed("Failed to show a frame");
        }
    }

    /// Bring what a client drew to the GPU, and give it its buffer back when nothing needs it.
    pub fn upload(&mut self, surface: &mut Surface) {
        let Some(buffer) = surface.buffer.take() else {
            return;
        };
        let damage = std::mem::take(&mut surface.damage);
        let mut is_shared = false;
        if let Some(pixels) = Buffer::of(&buffer) {
            let (width, height) = (pixels.width, pixels.height);
            if width <= self.max_texture && height <= self.max_texture {
                let image = pixels.image.get_or_init(|| Image::of(self.display, pixels));
                is_shared = image.is_some();
                let picture = Picture {
                    texture: TextureId::default(),
                    size: (width, height),
                    opaque: pixels.opaque,
                    is_shared,
                };
                let picture = self.picture(surface.picture, picture);
                if let Some(image) = image {
                    self.share(picture.texture, image);
                } else if Some(picture) == surface.picture {
                    self.write(picture.texture, pixels, &damage);
                } else {
                    self.write(picture.texture, pixels, &[[0, 0, width, height]]);
                }
                surface.picture = Some(picture);
            }
        }
        let last = surface.shown.take();
        if let Some(last) = last.filter(|it| *it != buffer) {
            self.give_back(last);
        }
        if is_shared {
            surface.shown = Some(buffer);
        } else {
            buffer.release();
        }
    }

    /// Tells when the GPU has done all it was asked for until now.
    fn fence(&self) -> Option<OwnedFd> {
        const NATIVE_FENCE: u32 = 0x3144;
        unsafe {
            let fence = eglCreateSyncKHR(self.display, NATIVE_FENCE, null());
            self.painter.gl().flush();
            let done = eglDupNativeFenceFDANDROID(self.display, fence);
            eglDestroySyncKHR(self.display, fence);
            (done >= 0).then(|| OwnedFd::from_raw_fd(done))
        }
    }

    /// The GPU may still read it for the last frame.
    fn give_back(&mut self, buffer: WlBuffer) {
        if let Some(done) = self.fence() {
            self.in_use.push((done, buffer));
        } else {
            unsafe { self.painter.gl().finish() };
            buffer.release();
        }
    }

    /// Give back what the GPU has read by now. `wait` gets what tells when it has read the others.
    pub fn give_back_read(&mut self, mut wait: impl FnMut(BorrowedFd)) {
        self.in_use.retain(|(done, buffer)| {
            let reads = is_pending(done);
            if reads {
                wait(done.as_fd());
            } else {
                buffer.release();
            }
            reads
        });
    }

    /// The last picture if it still fits, or a new one like this without anything in it.
    fn picture(&mut self, last: Option<Picture>, new: Picture) -> Picture {
        if let Some(last) = last.filter(|it| {
            Picture {
                texture: it.texture,
                ..new
            } == *it
        }) {
            return last;
        }
        let gl = self.painter.gl().clone();
        let texture = unsafe {
            let texture = gl.create_texture().expect("Out of GPU memory");
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            if !new.is_shared {
                gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, new.size.0, new.size.1);
            }
            #[rustfmt::skip]
            let parameters = [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                // Linux apps draw blue first.
                (glow::TEXTURE_SWIZZLE_R, glow::BLUE),
                (glow::TEXTURE_SWIZZLE_B, glow::RED),
                (glow::TEXTURE_SWIZZLE_A, if new.opaque { glow::ONE } else { glow::ALPHA }),
            ];
            for (name, value) in parameters {
                gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
            }
            texture
        };
        let texture = match last {
            Some(last) => {
                self.painter.replace_native_texture(last.texture, texture);
                last.texture
            }
            None => self.painter.register_native_texture(texture),
        };
        Picture { texture, ..new }
    }

    fn share(&self, texture: TextureId, image: &Image) {
        let gl = self.painter.gl();
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, self.painter.texture(texture));
            glEGLImageTargetTexture2DOES(glow::TEXTURE_2D, image.image);
        }
    }

    fn write(&self, texture: TextureId, buffer: &Buffer, areas: &[Area]) {
        buffer.read(|bytes| self.write_bytes(texture, buffer, bytes, areas));
    }

    fn write_bytes(&self, texture: TextureId, buffer: &Buffer, bytes: &[u8], areas: &[Area]) {
        let gl = self.painter.gl();
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, self.painter.texture(texture));
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, buffer.stride);
            for [left, top, right, bottom] in areas {
                let (left, top) = ((*left).max(0), (*top).max(0));
                let (right, bottom) = ((*right).min(buffer.width), (*bottom).min(buffer.height));
                if left >= right || top >= bottom {
                    continue;
                }
                gl.pixel_store_i32(glow::UNPACK_SKIP_PIXELS, left);
                gl.pixel_store_i32(glow::UNPACK_SKIP_ROWS, top);
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    left,
                    top,
                    right - left,
                    bottom - top,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    PixelUnpackData::Slice(Some(bytes)),
                );
            }
            // As egui expects them.
            for name in [
                glow::UNPACK_ROW_LENGTH,
                glow::UNPACK_SKIP_PIXELS,
                glow::UNPACK_SKIP_ROWS,
            ] {
                gl.pixel_store_i32(name, 0);
            }
        }
    }
}
