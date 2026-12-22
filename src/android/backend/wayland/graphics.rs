//! The EGL and GLES side of the compositor: draws to the phone's window, or to an external
//! monitor or wireless display instead while one is connected.

use crate::android::external_display::ExternalSurface;
use android_activity::AndroidApp;
use khronos_egl::DynamicInstance;
use smithay::backend::egl::display::PixelFormat;
use smithay::{
    backend::{
        egl::{
            context::{GlAttributes, PixelFormatRequirements},
            display::EGLDisplay,
            native::EGLNativeSurface,
            EGLContext, EGLSurface,
        },
        renderer::{
            gles::{GlesRenderer, GlesTarget},
            Bind, Color32F, Frame, Renderer,
        },
        SwapBuffersError,
    },
    utils::{Physical, Rectangle, Size, Transform},
};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
struct ContextCandidate {
    label: &'static str,
    attributes: GlAttributes,
    pixel_format: PixelFormatRequirements,
}

fn create_egl_context(display: &EGLDisplay) -> Result<EGLContext, String> {
    let candidates = [
        // Prefer 8-bit RGBA_8888 first: matches wl_shm, AHardwareBuffer, and MediaCodec H.264 surfaces.
        ContextCandidate {
            label: "OpenGL ES 3.0 with 8-bit hardware-accelerated surface",
            attributes: GlAttributes {
                version: (3, 0),
                profile: None,
                debug: cfg!(debug_assertions),
                vsync: false,
            },
            pixel_format: PixelFormatRequirements::_8_bit(),
        },
        ContextCandidate {
            label: "OpenGL ES 3.0 with 10-bit hardware-accelerated surface",
            attributes: GlAttributes {
                version: (3, 0),
                profile: None,
                debug: cfg!(debug_assertions),
                vsync: false,
            },
            pixel_format: PixelFormatRequirements::_10_bit(),
        },
        ContextCandidate {
            label: "OpenGL ES 3.0 with 8-bit emulator-friendly surface",
            attributes: GlAttributes {
                version: (3, 0),
                profile: None,
                debug: cfg!(debug_assertions),
                vsync: false,
            },
            pixel_format: PixelFormatRequirements {
                hardware_accelerated: None,
                color_bits: Some(24),
                float_color_buffer: false,
                alpha_bits: Some(8),
                depth_bits: Some(24),
                stencil_bits: Some(8),
                multisampling: None,
            },
        },
        ContextCandidate {
            label: "OpenGL ES 2.0 with 8-bit emulator-friendly surface",
            attributes: GlAttributes {
                version: (2, 0),
                profile: None,
                debug: cfg!(debug_assertions),
                vsync: false,
            },
            pixel_format: PixelFormatRequirements {
                hardware_accelerated: None,
                color_bits: Some(24),
                float_color_buffer: false,
                alpha_bits: Some(8),
                depth_bits: Some(24),
                stencil_bits: Some(8),
                multisampling: None,
            },
        },
    ];
    let mut errors = Vec::with_capacity(candidates.len());

    for candidate in candidates {
        match EGLContext::new_with_config(display, candidate.attributes, candidate.pixel_format) {
            Ok(context) => {
                if !errors.is_empty() {
                    log::warn!(
                        "Using EGL fallback after {} failed attempt(s): {}",
                        errors.len(),
                        candidate.label
                    );
                }
                return Ok(context);
            }
            Err(error) => {
                log::warn!("Failed EGL candidate '{}': {}", candidate.label, error);
                errors.push(format!("{}: {}", candidate.label, error));
            }
        }
    }

    Err(format!(
        "Failed to create EGLContext. Tried: {}",
        errors.join(" | ")
    ))
}

pub struct AndroidNativeSurface {
    window: NonNull<c_void>,
}

unsafe impl Send for AndroidNativeSurface {}

unsafe impl EGLNativeSurface for AndroidNativeSurface {
    unsafe fn create(
        &self,
        display: &Arc<smithay::backend::egl::display::EGLDisplayHandle>,
        config_id: smithay::backend::egl::ffi::egl::types::EGLConfig,
    ) -> Result<*const std::os::raw::c_void, smithay::backend::egl::EGLError> {
        let surface = smithay::backend::egl::ffi::egl::CreateWindowSurface(
            display.handle,
            config_id,
            self.window.as_ptr(),
            std::ptr::null(),
        );
        if surface.is_null() {
            return Err(smithay::backend::egl::EGLError::BadSurface);
        }
        Ok(surface)
    }
}

fn create_egl_display() -> Result<EGLDisplay, Box<dyn std::error::Error>> {
    // Load the EGL library
    let lib = unsafe { libloading::Library::new("libEGL.so") }?;
    let egl = unsafe { DynamicInstance::<khronos_egl::EGL1_4>::load_required_from(lib) }?;

    // Get the display
    let display = unsafe { egl.get_display(khronos_egl::DEFAULT_DISPLAY) }
        .expect("Failed to get EGL display");

    // Initialize the display
    let (_major, _minor) = egl.initialize(display)?;

    // Choose an EGL configuration
    let config_attribs = [khronos_egl::NONE];
    let config = egl
        .choose_first_config(display, &config_attribs)
        .expect("Failed to choose EGL config")
        .expect("No suitable EGL config found");

    // Create the EGLDisplay from raw pointers
    let egl_display = unsafe {
        EGLDisplay::from_raw(
            display.as_ptr() as *mut c_void,
            config.as_ptr() as *mut c_void,
        )
    }
    .expect("Failed to create EGL display");

    Ok(egl_display)
}

fn native_window(android_app: &AndroidApp) -> Result<NonNull<c_void>, String> {
    android_app
        .native_window()
        .map(|window| window.ptr().cast())
        .ok_or_else(|| "The app has no window".to_string())
}

fn create_window_surface(
    display: &EGLDisplay,
    pixel_format: PixelFormat,
    context: &EGLContext,
    window: NonNull<c_void>,
) -> Result<EGLSurface, String> {
    unsafe {
        EGLSurface::new(
            display,
            pixel_format,
            context.config_id(),
            AndroidNativeSurface { window },
        )
    }
    .map_err(|error| format!("Failed to create EGLSurface: {error}"))
}

pub struct Graphics {
    android_app: AndroidApp,
    renderer: GlesRenderer,
    display: EGLDisplay,
    /// The phone's own window; gone while the app is in the background.
    egl_surface: Option<EGLSurface>,
    damage_tracking: bool,
    bind_size: Option<Size<i32, Physical>>,
    pixel_format: PixelFormat,
    /// Drawn to instead of `window` while an external monitor is connected.
    external: Option<ExternalTarget>,
}

struct ExternalTarget {
    egl_surface: EGLSurface,
    bind_size: Option<Size<i32, Physical>>,
    // Declared last: the EGL surface must go before the native window it was created on.
    surface: Arc<ExternalSurface>,
}

impl Graphics {
    /// Starts drawing to the phone's window, which has to be there.
    pub fn new(android_app: &AndroidApp) -> Result<Self, String> {
        let window = native_window(android_app)?;
        let display = create_egl_display()
            .map_err(|error| format!("Failed to create EGLDisplay: {error:?}"))?;
        let context = create_egl_context(&display)?;
        let pixel_format = context
            .pixel_format()
            .ok_or_else(|| "EGL context did not expose a pixel format".to_string())?;
        let surface = create_window_surface(&display, pixel_format, &context, window)?;
        let _ = context.unbind();
        let renderer = unsafe { GlesRenderer::new(context) }
            .map_err(|error| format!("Failed to create GLES Renderer: {error}"))?;

        Ok(Self {
            android_app: android_app.clone(),
            damage_tracking: display.supports_damage(),
            display,
            egl_surface: Some(surface),
            bind_size: None,
            pixel_format,
            external: None,
            renderer,
        })
    }

    /// Draw to `surface` from now on, until `detach_external`.
    pub fn attach_external(&mut self, surface: Arc<ExternalSurface>) -> Result<(), String> {
        // A native window takes one EGL surface at a time.
        self.external = None;
        let egl_surface = create_window_surface(
            &self.display,
            self.pixel_format,
            self.renderer.egl_context(),
            surface.native_window(),
        )
        .map_err(|error| format!("{error} (for the external display)"))?;
        self.external = Some(ExternalTarget {
            egl_surface,
            bind_size: None,
            surface,
        });
        Ok(())
    }

    pub fn detach_external(&mut self) {
        self.external = None;
    }

    /// Let go of the phone's window as the app goes to the background, but keep drawing to the
    /// external monitor.
    pub fn suspend_window(&mut self) {
        self.egl_surface = None;
        self.bind_size = None;
    }

    pub fn window_visible(&self) -> bool {
        self.egl_surface.is_some()
    }

    /// Draw to the phone's window again once the app is back, if it had been let go.
    pub fn resume_window(&mut self) -> Result<(), String> {
        if self.egl_surface.is_some() {
            return Ok(());
        }
        let surface = create_window_surface(
            &self.display,
            self.pixel_format,
            self.renderer.egl_context(),
            native_window(&self.android_app)?,
        )?;
        self.egl_surface = Some(surface);
        Ok(())
    }

    /// Fill the phone's own window with one color, for when it serves as a trackpad.
    pub fn paint_window(&mut self, color: Color32F) -> Result<(), String> {
        let size = self.window_size();
        let Some(egl_surface) = self.egl_surface.as_mut() else {
            return Ok(());
        };
        if Some(size) != self.bind_size {
            egl_surface.resize(size.w, size.h, 0, 0);
            self.bind_size = Some(size);
        }
        {
            let mut framebuffer = self
                .renderer
                .bind(egl_surface)
                .map_err(|error| format!("Failed to bind the window: {error}"))?;
            let mut frame = self
                .renderer
                .render(&mut framebuffer, size, Transform::Normal)
                .map_err(|error| format!("Failed to render the window: {error:?}"))?;
            frame
                .clear(color, &[Rectangle::from_size(size)])
                .map_err(|error| format!("Failed to clear the window: {error:?}"))?;
            let _ = frame
                .finish()
                .map_err(|error| format!("Failed to finish the window: {error:?}"))?;
        }
        egl_surface
            .swap_buffers(None)
            .map_err(|error| format!("Failed to submit the window: {error}"))
    }

    /// Size of the phone's window.
    pub fn window_size(&self) -> Size<i32, Physical> {
        match self.android_app.native_window() {
            Some(window) => (window.width(), window.height()).into(),
            None => Size::default(),
        }
    }

    /// The external monitor being drawn to, if any.
    pub fn external_surface(&self) -> Option<&Arc<ExternalSurface>> {
        self.external.as_ref().map(|target| &target.surface)
    }

    /// Size of what is drawn to: the external monitor if there is one, otherwise the window.
    pub fn output_size(&self) -> Size<i32, Physical> {
        match &self.external {
            Some(target) => (target.surface.width, target.surface.height).into(),
            None => self.window_size(),
        }
    }

    /// Raw handle of the EGL display the renderer runs on.
    pub fn egl_display(&self) -> smithay::backend::egl::ffi::egl::types::EGLDisplay {
        self.display.get_display_handle().handle
    }

    /// Start a frame on what is drawn to.
    pub fn bind(&mut self) -> Result<(&mut GlesRenderer, GlesTarget<'_>), SwapBuffersError> {
        // NOTE: we must resize before making the current context current, otherwise the back
        // buffer will be latched. Some nvidia drivers may not like it, but a lot of wayland
        // software does the order that way due to mesa latching back buffer on each
        // `make_current`.
        let output_size = self.output_size();
        let (egl_surface, bind_size) = match (&mut self.external, &mut self.egl_surface) {
            (Some(target), _) => (&mut target.egl_surface, &mut target.bind_size),
            (None, Some(egl_surface)) => (egl_surface, &mut self.bind_size),
            (None, None) => {
                return Err(SwapBuffersError::TemporaryFailure(
                    "the app is in the background".into(),
                ))
            }
        };
        if Some(output_size) != *bind_size {
            egl_surface.resize(output_size.w, output_size.h, 0, 0);
        }
        *bind_size = Some(output_size);

        let fb = self.renderer.bind(egl_surface)?;

        Ok((&mut self.renderer, fb))
    }

    /// Submits the back buffer to the window by swapping, requires the window to be previously
    /// bound (see [`Graphics::bind`]).
    pub fn submit(
        &mut self,
        damage: Option<&[Rectangle<i32, Physical>]>,
    ) -> Result<(), SwapBuffersError> {
        let (egl_surface, bind_size, recordable) = match (&self.external, &self.egl_surface) {
            (Some(target), _) => (
                &target.egl_surface,
                target.bind_size,
                target.surface.recordable,
            ),
            (None, Some(egl_surface)) => (egl_surface, self.bind_size, false),
            (None, None) => {
                return Err(SwapBuffersError::TemporaryFailure(
                    "the app is in the background".into(),
                ))
            }
        };
        let mut damage = match damage {
            Some(damage) if self.damage_tracking && !recordable && !damage.is_empty() => {
                let bind_size = bind_size.expect("submitting without ever binding the renderer.");
                let damage = damage
                    .iter()
                    .map(|rect| {
                        Rectangle::new(
                            (rect.loc.x, bind_size.h - rect.loc.y - rect.size.h).into(),
                            rect.size,
                        )
                    })
                    .collect::<Vec<_>>();
                Some(damage)
            }
            _ => None,
        };

        if recordable {
            set_android_presentation_time(
                self.display.get_display_handle().handle,
                egl_surface.get_surface_handle(),
            );
        }
        egl_surface.swap_buffers(damage.as_deref_mut())?;
        Ok(())
    }
}

/// Stamp a monotonic presentation timestamp on `MediaCodec`'s `EGLSurface` when supported.
fn set_android_presentation_time(
    display: smithay::backend::egl::ffi::egl::types::EGLDisplay,
    surface: smithay::backend::egl::ffi::egl::types::EGLSurface,
) {
    use std::sync::OnceLock;

    type EglPresentationTimeFn =
        unsafe extern "C" fn(
            smithay::backend::egl::ffi::egl::types::EGLDisplay,
            smithay::backend::egl::ffi::egl::types::EGLSurface,
            i64,
        ) -> smithay::backend::egl::ffi::egl::types::EGLBoolean;

    static PRESENTATION_TIME_FN: OnceLock<Option<EglPresentationTimeFn>> = OnceLock::new();
    let func = *PRESENTATION_TIME_FN.get_or_init(|| unsafe {
        let ptr = smithay::backend::egl::ffi::egl::GetProcAddress(
            b"eglPresentationTimeANDROID\0".as_ptr() as *const _,
        );
        if ptr.is_null() {
            None
        } else {
            Some(std::mem::transmute::<*const c_void, EglPresentationTimeFn>(
                ptr as *const c_void,
            ))
        }
    });

    if let Some(f) = func {
        #[repr(C)]
        struct Timespec {
            tv_sec: i64,
            tv_nsec: i64,
        }
        const CLOCK_MONOTONIC: std::os::raw::c_int = 1;
        extern "C" {
            fn clock_gettime(clk_id: std::os::raw::c_int, tp: *mut Timespec)
                -> std::os::raw::c_int;
        }
        let mut ts = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        unsafe {
            if clock_gettime(CLOCK_MONOTONIC, &mut ts) == 0 {
                let nanos = ts
                    .tv_sec
                    .saturating_mul(1_000_000_000)
                    .saturating_add(ts.tv_nsec);
                f(display, surface, nanos);
            }
        }
    }
}
