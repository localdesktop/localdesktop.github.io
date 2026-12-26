//! Draws the desktop with the GPU.

use std::{
    collections::HashMap,
    ffi::{c_char, c_void, CStr, CString},
    os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc,
    },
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
    gpu::{alloc_test_dmabuf, is_mali, look_for_hint, probe_ahb_layout, share},
    server::{Area, Buffer, Picture, Screen, Surface},
};

type Egl = *mut c_void;

#[link(name = "EGL")]
extern "C" {
    fn eglGetDisplay(native: *mut c_void) -> Egl;
    fn eglInitialize(display: Egl, major: *mut i32, minor: *mut i32) -> u32;
    fn eglQueryString(display: Egl, name: i32) -> *const c_char;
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
const EGL_EXTENSIONS: i32 = 0x3055;
const EGL_LINUX_DMA_BUF_EXT: u32 = 0x3270;
const EGL_WIDTH: i32 = 0x3057;
const EGL_HEIGHT: i32 = 0x3056;
const EGL_LINUX_DRM_FOURCC_EXT: i32 = 0x3271;
const EGL_DMA_BUF_PLANE0_FD_EXT: i32 = 0x3272;
const EGL_DMA_BUF_PLANE0_OFFSET_EXT: i32 = 0x3273;
const EGL_DMA_BUF_PLANE0_PITCH_EXT: i32 = 0x3274;
const EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT: i32 = 0x3443;
const EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT: i32 = 0x3444;
/// `DRM_FORMAT_ABGR8888` (`[R, G, B, A]` in memory) matches `AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM`
/// and `glTexSubImage2D(GL_RGBA)`, so the existing R<->B texture swizzle works identically.
const DRM_FORMAT_ABGR8888: i32 = u32::from_le_bytes(*b"AB24") as i32;

fn egl_has_extension(display: Egl, wanted: &str) -> bool {
    let ptr = unsafe { eglQueryString(display, EGL_EXTENSIONS) };
    if ptr.is_null() {
        return false;
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .is_ok_and(|exts| exts.split_whitespace().any(|ext| ext == wanted))
}

/// The texture of our own mouse pointers. egui counts its textures from 0.
pub const CURSOR: TextureId = TextureId::Managed(u64::MAX);

/// Memory of a client that our GPU can read.
pub struct Image {
    display: Egl,
    image: Egl,
}

impl Image {
    fn from_dmabuf(
        display: Egl,
        fd: i32,
        size: (i32, i32),
        stride_pixels: i32,
        with_modifier: bool,
    ) -> Option<Self> {
        let pitch = stride_pixels.checked_mul(4)?;
        let attrs_mod = [
            EGL_WIDTH,
            size.0,
            EGL_HEIGHT,
            size.1,
            EGL_LINUX_DRM_FOURCC_EXT,
            DRM_FORMAT_ABGR8888,
            EGL_DMA_BUF_PLANE0_FD_EXT,
            fd,
            EGL_DMA_BUF_PLANE0_OFFSET_EXT,
            0,
            EGL_DMA_BUF_PLANE0_PITCH_EXT,
            pitch,
            EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT,
            0,
            EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT,
            0,
            NONE,
        ];
        let attrs_plain = [
            EGL_WIDTH,
            size.0,
            EGL_HEIGHT,
            size.1,
            EGL_LINUX_DRM_FOURCC_EXT,
            DRM_FORMAT_ABGR8888,
            EGL_DMA_BUF_PLANE0_FD_EXT,
            fd,
            EGL_DMA_BUF_PLANE0_OFFSET_EXT,
            0,
            EGL_DMA_BUF_PLANE0_PITCH_EXT,
            pitch,
            NONE,
        ];
        let attrs = if with_modifier {
            attrs_mod.as_ptr()
        } else {
            attrs_plain.as_ptr()
        };
        let image = unsafe {
            eglCreateImageKHR(
                display,
                null_mut(),
                EGL_LINUX_DMA_BUF_EXT,
                null_mut(),
                attrs,
            )
        };
        (!image.is_null()).then_some(Self { display, image })
    }

    fn of(
        display: Egl,
        pixels: &Buffer,
        dmabuf_import: bool,
        dmabuf_modifiers: bool,
    ) -> Option<Self> {
        const NATIVE_BUFFER: u32 = 0x3140;
        static LOGGED: AtomicU8 = AtomicU8::new(0);
        let memory = pixels.memory()?;
        let size = (pixels.width, pixels.height);
        if dmabuf_import {
            if let Some(img) =
                Self::from_dmabuf(display, memory.as_raw_fd(), size, pixels.stride, false)
            {
                if LOGGED.fetch_or(1, Ordering::Relaxed) & 1 == 0 {
                    log::info!(
                        "dmabuf zero-copy: EGL_LINUX_DMA_BUF_EXT ok ({size:?}, stride={} px)",
                        pixels.stride
                    );
                }
                return Some(img);
            }
            if dmabuf_modifiers {
                if let Some(img) =
                    Self::from_dmabuf(display, memory.as_raw_fd(), size, pixels.stride, true)
                {
                    if LOGGED.fetch_or(2, Ordering::Relaxed) & 2 == 0 {
                        log::info!(
                            "dmabuf zero-copy: EGL_LINUX_DMA_BUF_EXT (mod=0) ok ({size:?}, stride={} px)",
                            pixels.stride
                        );
                    }
                    return Some(img);
                }
            }
        }
        let image = share(memory, size, pixels.stride, |buffer| unsafe {
            eglCreateImageKHR(display, null_mut(), NATIVE_BUFFER, buffer, [NONE].as_ptr())
        });
        if let Some(image) = image.filter(|it| !it.is_null()) {
            if LOGGED.fetch_or(4, Ordering::Relaxed) & 4 == 0 {
                log::info!(
                    "dmabuf zero-copy: AHardwareBuffer share ok ({size:?}, stride={} px)",
                    pixels.stride
                );
            }
            return Some(Self { display, image });
        }
        if LOGGED.fetch_or(8, Ordering::Relaxed) & 8 == 0 {
            log::warn!(
                "dmabuf zero-copy failed ({size:?}, stride={} px, eglError=0x{:x}); using CPU upload fallback",
                pixels.stride,
                unsafe { eglGetError() }
            );
        }
        None
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        unsafe { eglDestroyImageKHR(self.display, self.image) };
    }
}

fn probe_mali_zero_copy(display: Egl, dmabuf_import: bool, dmabuf_modifiers: bool) {
    use std::sync::atomic::AtomicBool;
    static PROBED: AtomicBool = AtomicBool::new(false);
    if PROBED.swap(true, Ordering::Relaxed) {
        return;
    }
    const NATIVE_BUFFER: u32 = 0x3140;
    let native_buffer = egl_has_extension(display, "EGL_ANDROID_image_native_buffer");
    log::info!(
        "Mali probe: EGL dmabuf_import={dmabuf_import}, dmabuf_modifiers={dmabuf_modifiers}, native_buffer={native_buffer}"
    );
    probe_ahb_layout((400, 600));
    probe_ahb_layout((1080, 2400));
    let Some(fd) = alloc_test_dmabuf(64 * 64 * 4) else {
        log::warn!("Mali probe: /dev/dma_heap/system test alloc failed");
        return;
    };
    let fd = Arc::new(fd);
    if dmabuf_import {
        let plain = Image::from_dmabuf(display, fd.as_raw_fd(), (64, 64), 64, false);
        let err = if plain.is_some() {
            0
        } else {
            unsafe { eglGetError() }
        };
        log::info!(
            "Mali probe: EGL_LINUX_DMA_BUF_EXT (64x64, no mod) -> ok={} err=0x{err:x}",
            plain.is_some()
        );
        drop(plain);
        if dmabuf_modifiers {
            let with_mod = Image::from_dmabuf(display, fd.as_raw_fd(), (64, 64), 64, true);
            let err = if with_mod.is_some() {
                0
            } else {
                unsafe { eglGetError() }
            };
            log::info!(
                "Mali probe: EGL_LINUX_DMA_BUF_EXT (64x64, mod=0) -> ok={} err=0x{err:x}",
                with_mod.is_some()
            );
            drop(with_mod);
        }
    }
    let ahb = share(&fd, (64, 64), 64, |buffer| unsafe {
        let img = eglCreateImageKHR(display, null_mut(), NATIVE_BUFFER, buffer, [NONE].as_ptr());
        let ok = !img.is_null();
        let err = if ok { 0 } else { eglGetError() };
        if ok {
            eglDestroyImageKHR(display, img);
        }
        (ok, err)
    });
    match ahb {
        Some((ok, err)) => {
            log::info!("Mali probe: AHB gpu::share (64x64) -> ok={ok} err=0x{err:x}")
        }
        None => log::info!(
            "Mali probe: AHB gpu::share (64x64) -> skipped (stride mismatch or handle error)"
        ),
    }
}

/// Run the one-shot Mali EGL/Gralloc probe early at app startup (even before Arch setup completes).
pub fn probe_mali_early() {
    if !is_mali() {
        return;
    }
    unsafe {
        let display = eglGetDisplay(null_mut());
        if display.is_null() || eglInitialize(display, null_mut(), null_mut()) == 0 {
            log::warn!(
                "Mali probe: early eglInitialize failed: 0x{:x}",
                eglGetError()
            );
            return;
        }
        let dmabuf_import = egl_has_extension(display, "EGL_EXT_image_dma_buf_import");
        let dmabuf_modifiers = egl_has_extension(display, "EGL_EXT_image_dma_buf_import_modifiers");
        probe_mali_zero_copy(display, dmabuf_import, dmabuf_modifiers);
    }
}

pub struct Renderer {
    display: Egl,
    config: Egl,
    context: Egl,
    /// One pixel, for the GPU to work without a window.
    spare: Egl,
    /// Its window belongs to Android.
    surface: Option<Egl>,
    /// Of the window when it began to draw to it. It has to begin again if that changes, or the
    /// next frame may still have the old size.
    pub size: (i32, i32),
    painter: Painter,
    /// The buffers of clients that the GPU still reads, and what tells when it is done.
    in_use: Vec<(OwnedFd, WlBuffer)>,
    /// What textures were made from, except for the one with the letters: egui has its picture.
    images: HashMap<TextureId, ImageDelta>,
    max_texture: i32,
    dmabuf_import: bool,
    dmabuf_modifiers: bool,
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
            let dmabuf_import = egl_has_extension(display, "EGL_EXT_image_dma_buf_import");
            let dmabuf_modifiers =
                egl_has_extension(display, "EGL_EXT_image_dma_buf_import_modifiers");
            if is_mali() {
                probe_mali_zero_copy(display, dmabuf_import, dmabuf_modifiers);
            }
            look_for_hint(|| {
                painter.gl().clear(glow::COLOR_BUFFER_BIT);
                painter.gl().flush();
            });
            Ok(Self {
                display,
                config,
                context,
                spare,
                surface: None,
                size: (0, 0),
                max_texture: painter.gl().get_parameter_i32(glow::MAX_TEXTURE_SIZE),
                dmabuf_import,
                dmabuf_modifiers,
                painter,
                in_use: Vec::new(),
                images: HashMap::new(),
                is_lost: false,
            })
        }
    }

    pub fn max_texture(&self) -> usize {
        self.max_texture as usize
    }

    /// Draw to this window from now on. Without one, let go of the last, which Android is about to
    /// take away.
    pub fn show_on(&mut self, window: Option<&NativeWindow>) {
        unsafe {
            eglMakeCurrent(self.display, self.spare, self.spare, self.context);
            if let Some(old) = self.surface.take() {
                eglDestroySurface(self.display, old);
            }
            let Some(window) = window else { return };
            self.size = (window.width(), window.height());
            let window = window.ptr().as_ptr().cast();
            let surface =
                eglCreateWindowSurface(self.display, self.config, window, [NONE].as_ptr());
            if surface.is_null()
                || eglMakeCurrent(self.display, surface, surface, self.context) == 0
            {
                self.failed("Failed to draw to a window");
            }
            self.surface = Some(surface).filter(|it| !it.is_null());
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
        self.painter.destroy();
        let surface = self.surface.unwrap_or(self.spare);
        (self.context, self.painter) = unsafe {
            eglDestroyContext(self.display, self.context);
            start(self.display, self.config, surface).expect("Failed to start the GPU again")
        };
        self.load(TextureId::default(), &ctx.fonts(|it| it.image()));
        for (id, image) in &self.images {
            self.painter.set_texture(*id, image);
        }
        true
    }

    pub fn is_showing(&self) -> bool {
        self.surface.is_some()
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

    /// The pixels of what a client drew.
    pub fn read(&self, picture: Picture) -> ColorImage {
        let gl = self.painter.gl();
        let (width, height) = picture.size;
        let mut bytes = vec![0; (width * height * 4) as usize];
        unsafe {
            let buffer = gl.create_framebuffer().expect("Out of GPU memory");
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(buffer));
            gl.framebuffer_texture_2d(
                glow::READ_FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                self.painter.texture(picture.texture),
                0,
            );
            let into = PixelPackData::Slice(Some(&mut bytes));
            gl.read_pixels(0, 0, width, height, glow::RGBA, glow::UNSIGNED_BYTE, into);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
            gl.delete_framebuffer(buffer);
        }
        let color = |it: &[u8]| {
            let alpha = if picture.opaque { 255 } else { it[3] };
            Color32::from_rgba_premultiplied(it[2], it[1], it[0], alpha)
        };
        let pixels = bytes.chunks_exact(4).map(color).collect();
        ColorImage::new([width as usize, height as usize], pixels)
    }

    pub fn free_textures(&mut self, old: impl IntoIterator<Item = TextureId>) {
        for id in old {
            self.painter.free_texture(id);
            self.images.remove(&id);
        }
    }

    /// `top` is on top of the shapes.
    pub fn paint(
        &mut self,
        screen: Screen,
        shapes: &[ClippedPrimitive],
        top: Option<ClippedPrimitive>,
    ) {
        let Some(surface) = self.surface else { return };
        let size = [self.size.0 as u32, self.size.1 as u32];
        self.painter.clear(size, [0.0, 0.0, 0.0, 1.0]);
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
                let image = pixels.image.get_or_init(|| {
                    Image::of(
                        self.display,
                        pixels,
                        self.dmabuf_import,
                        self.dmabuf_modifiers,
                    )
                });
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

    /// The GPU may still read it for the last frame.
    fn give_back(&mut self, buffer: WlBuffer) {
        const NATIVE_FENCE: u32 = 0x3144;
        let done = unsafe {
            let fence = eglCreateSyncKHR(self.display, NATIVE_FENCE, null());
            self.painter.gl().flush();
            let done = eglDupNativeFenceFDANDROID(self.display, fence);
            eglDestroySyncKHR(self.display, fence);
            done
        };
        if done >= 0 {
            let done = unsafe { OwnedFd::from_raw_fd(done) };
            self.in_use.push((done, buffer));
        } else {
            unsafe { self.painter.gl().finish() };
            buffer.release();
        }
    }

    /// Give back what the GPU has read by now. `wait` gets what tells when it has read the others.
    pub fn give_back_read(&mut self, mut wait: impl FnMut(BorrowedFd)) {
        self.in_use.retain(|(done, buffer)| {
            let reads = poll(&mut [PollFd::new(done, PollFlags::IN)], 0) == Ok(0);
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
