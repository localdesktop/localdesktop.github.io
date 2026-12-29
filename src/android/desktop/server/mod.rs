//! The Wayland server the Linux apps connect to.
//!
//! All requests run on the main thread. The objects of a client that went away are destroyed in no
//! particular order, so nothing here may assume that a related object still exists. Events sent to
//! an object that is gone do nothing.
//!
//! Positions and sizes are in points: what Wayland calls logical pixels, `Screen::scale` of the
//! screen's pixels each.

pub mod capture;
mod content;
mod data;
mod dmabuf;
mod drag;
mod idle;
mod menus;
mod output;
mod pen;
mod pinch;
mod ping;
mod popup;
mod seat;
mod surface;
mod text_input;
mod toplevel;

pub use content::{mime_types, Content, CopiedPicture, HTML, URI_LIST};
pub use data::{paths, Data, Selection};
pub use dmabuf::UDMABUF;
pub use drag::{Drag, Dragged, Files, Icon, Received};
pub use menus::{is_x11, Program};
pub use output::{Screen, PHONE};
pub use popup::Popup;
pub use seat::{Cursor, Seat};
pub use surface::{Area, Buffer, Picture, Surface};
pub use text_input::{input_type, Field, TextInputs};
pub use toplevel::Toplevel;

use std::{collections::HashMap, time::Instant};

use capture::{ForPortal, Watched};
use egui::{TextureId, Vec2};
use menus::{GtkShell1, OrgKdeKwinAppmenuManager};
use pen::Pens;
use pinch::Pinches;
use rustix::time::{clock_gettime, ClockId};
use wayland_protocols::{
    ext::{
        foreign_toplevel_list::v1::server::ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1,
        image_capture_source::v1::server::{
            ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
            ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
        },
        image_copy_capture::v1::server::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
    },
    wp::{
        cursor_shape::v1::server::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
        fractional_scale::v1::server::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        idle_inhibit::zv1::server::{
            zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
            zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
        },
        linux_dmabuf::zv1::server::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        pointer_constraints::zv1::server::zwp_pointer_constraints_v1::ZwpPointerConstraintsV1,
        pointer_gestures::zv1::server::zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
        presentation_time::server::wp_presentation::WpPresentation,
        primary_selection::zv1::server::zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
        relative_pointer::zv1::server::zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        single_pixel_buffer::v1::server::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
        tablet::zv2::server::zwp_tablet_manager_v2::ZwpTabletManagerV2,
        text_input::zv3::server::zwp_text_input_manager_v3::ZwpTextInputManagerV3,
        viewporter::server::wp_viewporter::WpViewporter,
    },
    xdg::{
        activation::v1::server::xdg_activation_v1::XdgActivationV1,
        decoration::zv1::server::zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
        shell::server::xdg_wm_base::XdgWmBase,
        xdg_output::zv1::server::zxdg_output_manager_v1::ZxdgOutputManagerV1,
    },
};
use wayland_protocols_misc::server_decoration::server::org_kde_kwin_server_decoration_manager::OrgKdeKwinServerDecorationManager;
use wayland_server::{
    backend::ObjectId,
    protocol::{
        wl_compositor::WlCompositor, wl_data_device_manager::WlDataDeviceManager, wl_seat::WlSeat,
        wl_shm::WlShm, wl_subcompositor::WlSubcompositor, wl_surface::WlSurface,
    },
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use super::{
    gpu::has_gpu,
    places::Places,
    windows::{Grab, Window, WindowId},
};

pub struct Server {
    pub display: DisplayHandle,
    serial: u32,
    /// From left to right, never none.
    pub screens: Vec<Screen>,
    /// Which part of a virtual desktop is left of the edge between windows side by side, and above
    /// that between those below each other. Half of it if there is nothing here.
    pub splits: HashMap<(i32, usize), Vec2>,
    pub places: Places,
    pub surfaces: HashMap<ObjectId, Surface>,
    /// Bottom to top. A minimized one keeps its place.
    pub windows: Vec<Window>,
    /// Those that just closed, to fade out.
    pub closed: Vec<Window>,
    pub popups: Vec<Popup>,
    pub seat: Seat,
    pinches: Pinches,
    pub pens: Pens,
    /// The screen stays on while one of these surfaces is there to see, such as that of a video.
    inhibitors: Vec<(ZwpIdleInhibitorV1, WlSurface)>,
    pings: ping::Pings,
    pub watched: Watched,
    pub data: Data,
    pub text: TextInputs,
    pub grab: Option<Grab>,
    pub(super) last_window: WindowId,
    /// The window that gets the keys.
    pub focus: Option<WindowId>,
    /// How much of the bottom of the screen Android's keyboard covers right now, with the keys we
    /// add to it.
    pub covered: f32,
    /// How far the windows are moved up for it.
    pub pan: f32,
    /// Another desktop fills the screen, and has everything that ours would draw around it.
    pub is_guest: bool,
    /// The screen of an agent, which has nothing around the windows.
    pub is_agents: bool,
    /// When a window drew something else, or was opened, moved and so on.
    pub changed_at: Instant,
    /// Clients asked when to draw again since we last told them.
    pub new_callbacks: bool,
    /// Windows were opened, moved, renamed and so on.
    pub stale_layout: bool,
    /// When to call `Shell::keep_open`.
    pub keeps_at: Option<Instant>,
    /// Textures of surfaces that are gone.
    pub dropped_pictures: Vec<TextureId>,
    /// The time of the touch that is handled right now, which may have waited.
    pub touched_at: Option<u32>,
}

impl Server {
    pub fn new(display: DisplayHandle, seat: Seat, is_guest: bool, is_agents: bool) -> Self {
        display.create_global::<Self, WlCompositor, _>(6, Inert(()));
        display.create_global::<Self, WlSubcompositor, _>(1, Inert(()));
        display.create_global::<Self, WlShm, _>(1, ());
        display.create_global::<Self, WlDataDeviceManager, _>(3, Inert(()));
        display.create_global::<Self, ZwpPrimarySelectionDeviceManagerV1, _>(1, Inert(()));
        display.create_global::<Self, ZwpTextInputManagerV3, _>(1, Inert(()));
        display.create_global::<Self, XdgWmBase, _>(6, Inert(()));
        display.create_global::<Self, WlSeat, _>(8, ());
        display.create_global::<Self, ZxdgOutputManagerV1, _>(3, Inert(()));
        display.create_global::<Self, WpViewporter, _>(1, Inert(()));
        display.create_global::<Self, WpFractionalScaleManagerV1, _>(1, Inert(()));
        display.create_global::<Self, WpPresentation, _>(1, ());
        display.create_global::<Self, WpSinglePixelBufferManagerV1, _>(1, Inert(()));
        display.create_global::<Self, WpCursorShapeManagerV1, _>(1, Inert(()));
        display.create_global::<Self, ZwpRelativePointerManagerV1, _>(1, Inert(()));
        display.create_global::<Self, ZwpPointerConstraintsV1, _>(1, Inert(()));
        display.create_global::<Self, ZwpPointerGesturesV1, _>(2, Inert(()));
        display.create_global::<Self, ZwpTabletManagerV2, _>(1, Inert(()));
        display.create_global::<Self, ZwpIdleInhibitManagerV1, _>(1, Inert(()));
        display.create_global::<Self, ZxdgDecorationManagerV1, _>(1, Inert(()));
        display.create_global::<Self, OrgKdeKwinServerDecorationManager, _>(1, ());
        display.create_global::<Self, XdgActivationV1, _>(1, Inert(()));
        if !is_agents {
            display.create_global::<Self, OrgKdeKwinAppmenuManager, _>(2, ());
            display.create_global::<Self, GtkShell1, _>(1, ());
        }
        if !is_guest && !is_agents {
            display.create_global::<Self, ExtForeignToplevelListV1, _>(1, ());
            display.create_global::<Self, ExtOutputImageCaptureSourceManagerV1, _>(1, ForPortal);
            display.create_global::<Self, ExtForeignToplevelImageCaptureSourceManagerV1, _>(
                1, ForPortal,
            );
            display.create_global::<Self, ExtImageCopyCaptureManagerV1, _>(1, ForPortal);
        }
        if is_guest || has_gpu() {
            display.create_global::<Self, ZwpLinuxDmabufV1, _>(4, Inert(()));
        }
        Self {
            display,
            serial: 0,
            // Until Android shows our window.
            screens: vec![Screen::new(PHONE, "Phone".into(), (1, 1), 1.0)],
            splits: HashMap::new(),
            places: Places::load(),
            surfaces: HashMap::new(),
            windows: Vec::new(),
            closed: Vec::new(),
            popups: Vec::new(),
            seat,
            pinches: Pinches::default(),
            pens: Pens::default(),
            inhibitors: Vec::new(),
            pings: ping::Pings::default(),
            watched: Watched::default(),
            data: Data::default(),
            text: TextInputs::default(),
            grab: None,
            last_window: 0,
            focus: None,
            covered: 0.0,
            pan: 0.0,
            is_guest,
            is_agents,
            changed_at: Instant::now(),
            new_callbacks: false,
            stale_layout: true,
            keeps_at: None,
            dropped_pictures: Vec::new(),
            touched_at: None,
        }
    }

    pub fn serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1).max(1);
        self.serial
    }

    /// The clock of all events, in milliseconds. Android's have the same one.
    pub fn time(&self) -> u32 {
        let now = clock_gettime(ClockId::Monotonic);
        let now = (now.tv_sec * 1000 + now.tv_nsec / 1_000_000) as u32;
        self.touched_at.unwrap_or(now)
    }
}

/// User data of objects whose requests don't matter to us, and of globals that say nothing when
/// bound.
pub struct Inert<T>(pub T);

impl<I: Resource + 'static, T> Dispatch<I, Inert<T>> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &I,
        _: I::Request,
        _: &Inert<T>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl<I: Resource + 'static> GlobalDispatch<I, Inert<()>> for Server
where
    Self: Dispatch<I, ()>,
{
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<I>,
        _: &Inert<()>,
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}
