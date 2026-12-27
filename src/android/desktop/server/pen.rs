//! A pen, for apps that draw with it: how hard it is pressed and how it is held. To all others it
//! is a pointer.

use egui::Pos2;
use wayland_protocols::wp::tablet::zv2::server::{
    zwp_tablet_manager_v2::{self, ZwpTabletManagerV2},
    zwp_tablet_seat_v2::ZwpTabletSeatV2,
    zwp_tablet_tool_v2::{self, ButtonState, Capability, Type, ZwpTabletToolV2},
    zwp_tablet_v2::ZwpTabletV2,
};
use wayland_server::{
    backend::InvalidId, protocol::wl_surface::WlSurface, Client, DataInit, Dispatch, DisplayHandle,
    Resource,
};

use super::{seat::Cursor, Inert, Server};
use crate::android::{app::event_loop::BTN_LEFT, external_display::Pen};

/// The button of a pen that apps take for the right one of a mouse.
const BTN_STYLUS2: u32 = 0x14c;

/// What a client was told about.
struct Tablet {
    tablet: ZwpTabletV2,
    /// The pen and its eraser.
    tools: [ZwpTabletToolV2; 2],
}

#[derive(Default)]
pub struct Pens {
    /// The one that moves the pointer now.
    pub pen: Option<Pen>,
    /// The tool that the app under the pointer has instead of a pointer.
    pub(super) near: Option<usize>,
    tablets: Vec<Tablet>,
}

impl Server {
    pub(super) fn tool_for(&self, surface: &WlSurface) -> Option<usize> {
        let pen = self.pens.pen?;
        let mut tablets = self.pens.tablets.iter();
        let is_known = tablets.any(|it| it.tools[0].id().same_client_as(&surface.id()));
        is_known.then_some(pen.eraser.into())
    }

    /// It is gone, and nothing else moves the pointer yet.
    pub fn has_lost_pen(&self) -> bool {
        self.pens.near.is_some() && self.pens.pen.is_none()
    }

    /// The tools to tell what the pen does, and the surface and where on it that is.
    fn near(&self) -> impl Iterator<Item = (&Tablet, &ZwpTabletToolV2, &WlSurface, Pos2)> {
        let over = self.pens.near.zip(self.seat.hovered.as_ref());
        over.into_iter().flat_map(|(tool, (surface, place))| {
            let at = place.inverse() * self.seat.pointer;
            let tablets = self.pens.tablets.iter();
            let tablets = tablets.filter(|it| it.tools[0].id().same_client_as(&surface.id()));
            tablets.map(move |it| (it, &it.tools[tool], surface, at))
        })
    }

    fn pen_time(&self) -> u32 {
        self.pens.pen.map_or_else(|| self.time(), |it| it.time)
    }

    pub(super) fn enter_pen(&mut self, tool: usize) {
        let serial = self.serial();
        self.pens.near = Some(tool);
        for (tablet, tool, surface, at) in self.near() {
            tool.proximity_in(serial, &tablet.tablet, surface);
            tool.motion(at.x as f64, at.y as f64);
            tool.frame(self.pen_time());
        }
    }

    /// Returns whether the app under the pointer had it.
    pub(super) fn leave_pen(&mut self) -> bool {
        for button in self.seat.buttons.clone() {
            self.press_pen(button, false);
        }
        for (_, tool, ..) in self.near() {
            tool.proximity_out();
            tool.frame(self.pen_time());
        }
        self.pens.near.take().is_some()
    }

    pub(super) fn move_pen(&self) {
        let Some(pen) = self.pens.pen else {
            return;
        };
        for (_, tool, _, at) in self.near() {
            tool.motion(at.x as f64, at.y as f64);
            tool.pressure((pen.pressure * 65535.0) as u32);
            tool.tilt(pen.tilt.x as f64, pen.tilt.y as f64);
            tool.frame(pen.time);
        }
    }

    pub(super) fn press_pen(&mut self, button: u32, pressed: bool) {
        let serial = self.serial();
        for (_, tool, ..) in self.near() {
            match (button, pressed) {
                (BTN_LEFT, true) => tool.down(serial),
                (BTN_LEFT, false) => tool.up(),
                (_, true) => tool.button(serial, BTN_STYLUS2, ButtonState::Pressed),
                (_, false) => tool.button(serial, BTN_STYLUS2, ButtonState::Released),
            }
            tool.frame(self.pen_time());
        }
    }
}

impl Tablet {
    fn new(
        client: &Client,
        display: &DisplayHandle,
        seat: &ZwpTabletSeatV2,
    ) -> Result<Self, InvalidId> {
        let version = seat.version();
        let tablet: ZwpTabletV2 =
            client.create_resource::<_, _, Server>(display, version, Inert(()))?;
        seat.tablet_added(&tablet);
        tablet.name("Pen".into());
        tablet.done();
        let tool = |kind, serial| {
            let tool: ZwpTabletToolV2 =
                client.create_resource::<_, _, Server>(display, version, ())?;
            seat.tool_added(&tool);
            tool._type(kind);
            // Toolkits only know them apart by it.
            tool.hardware_serial(0, serial);
            tool.capability(Capability::Pressure);
            tool.capability(Capability::Tilt);
            tool.done();
            Ok(tool)
        };
        let tools = [tool(Type::Pen, 1)?, tool(Type::Eraser, 2)?];
        Ok(Self { tablet, tools })
    }
}

impl Dispatch<ZwpTabletManagerV2, ()> for Server {
    fn request(
        server: &mut Self,
        client: &Client,
        _: &ZwpTabletManagerV2,
        request: zwp_tablet_manager_v2::Request,
        _: &(),
        display: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_tablet_manager_v2::Request::GetTabletSeat { tablet_seat, .. } = request {
            let seat = init.init(tablet_seat, Inert(()));
            let tablets = &mut server.pens.tablets;
            tablets.retain(|it| it.tablet.is_alive());
            tablets.extend(Tablet::new(client, display, &seat));
        }
    }
}

impl Dispatch<ZwpTabletToolV2, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        tool: &ZwpTabletToolV2,
        request: zwp_tablet_tool_v2::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let zwp_tablet_tool_v2::Request::SetCursor {
            surface,
            hotspot_x,
            hotspot_y,
            ..
        } = request
        {
            server.set_cursor(&tool.id(), Cursor::of(surface, hotspot_x, hotspot_y));
        }
    }
}
