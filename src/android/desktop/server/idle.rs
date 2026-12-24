//! `zwp_idle_inhibit_manager_v1`: apps that want the screen to stay on.

use wayland_protocols::wp::idle_inhibit::zv1::server::zwp_idle_inhibit_manager_v1::{
    Request, ZwpIdleInhibitManagerV1,
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, Resource};

use super::{Inert, Server};

impl Server {
    pub fn stays_awake(&self) -> bool {
        self.inhibitors.iter().any(|(inhibitor, surface)| {
            let window = self.window_of_surface(surface);
            let window = window.and_then(|it| self.find(it));
            inhibitor.is_alive() && window.is_some_and(|it| it.is_shown(self))
        })
    }
}

impl Dispatch<ZwpIdleInhibitManagerV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &ZwpIdleInhibitManagerV1,
        request: Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let Request::CreateInhibitor { id, surface } = request {
            server.inhibitors.retain(|(it, _)| it.is_alive());
            server.inhibitors.push((init.init(id, Inert(())), surface));
        }
    }
}
