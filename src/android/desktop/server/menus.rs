//! Apps tell where on D-Bus the menus of a window are, if we show them.

use std::{
    fs::read_to_string,
    os::unix::net::UnixStream,
    sync::{Mutex, PoisonError},
};

use rustix::net::sockopt::get_socket_peercred;
use wayland_server::{
    backend::ClientData, protocol::wl_surface::WlSurface, Client, DataInit, Dispatch,
    DisplayHandle, GlobalDispatch, New, Resource,
};

use self::protocol::{
    gtk_shell1, gtk_surface1, org_kde_kwin_appmenu, org_kde_kwin_appmenu_manager,
};
pub use self::protocol::{
    gtk_shell1::GtkShell1, org_kde_kwin_appmenu_manager::OrgKdeKwinAppmenuManager,
};
use super::Server;
use crate::android::desktop::dbus::menus::Source;

#[allow(clippy::all, dead_code, non_camel_case_types, unused)]
mod protocol {
    use wayland_server;
    use wayland_server::protocol::*;

    pub mod __interfaces {
        use wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("src/android/desktop/server/menus.xml");
    }
    use self::__interfaces::*;
    wayland_scanner::generate_server_code!("src/android/desktop/server/menus.xml");
}

/// The name of the program a client is, and the id of its process. The client itself can't be asked
/// while it looks at the globals.
pub struct Program(String, Option<i32>);

impl Program {
    pub fn behind(stream: &UnixStream) -> Self {
        let id = get_socket_peercred(stream).map(|it| it.pid.as_raw_nonzero().get());
        let name = id.map(|id| read_to_string(format!("/proc/{id}/comm")));
        let name = name.ok().and_then(Result::ok).unwrap_or_default();
        Self(name, id.ok())
    }

    /// The process that a surface belongs to. Those of X11 apps belong to all of these together.
    pub fn of(surface: &WlSurface) -> Option<i32> {
        let client = surface.client()?;
        client.get_data::<Self>()?.1.filter(|_| !is_x11(surface))
    }
}

impl ClientData for Program {}

/// LibreOffice knows only `GtkShell1`. All others get only `OrgKdeKwinAppmenuManager`:
/// `appmenu-gtk-module`, which tells the menus of GTK 3 apps, may not try both. It has none for
/// LibreOffice, and with `GtkShell1` GTK would tell of a window before the module does.
fn is_libreoffice(client: &Client) -> bool {
    is_program(client, "soffice.bin")
}

pub fn is_x11(surface: &WlSurface) -> bool {
    // The system cuts its name off.
    let is = |it: Client| is_program(&it, "xwayland-satell");
    surface.client().is_some_and(is)
}

pub(super) fn is_program(client: &Client, name: &str) -> bool {
    let program = client.get_data::<Program>();
    program.is_some_and(|it| it.0.trim_end() == name)
}

/// `global_menu_bar`: apps hide their own.
const SHOWS_MENUS: u32 = 2;

/// A surface, and what this object told of its menus.
type AppMenu = (WlSurface, Mutex<Option<Source>>);

impl GlobalDispatch<OrgKdeKwinAppmenuManager, ()> for Server {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<OrgKdeKwinAppmenuManager>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        !is_libreoffice(&client)
    }
}

impl Dispatch<OrgKdeKwinAppmenuManager, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &OrgKdeKwinAppmenuManager,
        request: org_kde_kwin_appmenu_manager::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let org_kde_kwin_appmenu_manager::Request::Create { id, surface } = request {
            init.init(id, (surface, Mutex::default()));
        }
    }
}

impl Dispatch<org_kde_kwin_appmenu::OrgKdeKwinAppmenu, AppMenu> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &org_kde_kwin_appmenu::OrgKdeKwinAppmenu,
        request: org_kde_kwin_appmenu::Request,
        (surface, menus): &AppMenu,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use org_kde_kwin_appmenu::Request::SetAddress;
        let Some(state) = server.surfaces.get_mut(&surface.id()) else {
            return;
        };
        let mut menus = menus.lock().unwrap_or_else(PoisonError::into_inner);
        if let SetAddress {
            service_name,
            object_path,
        } = request
        {
            *menus = Some(Source::canonical(service_name, object_path));
            state.menus = menus.clone();
        } else if state.menus == *menus {
            // Otherwise a newer object has replaced this one.
            state.menus = None;
        }
        server.stale_layout = true;
    }
}

impl GlobalDispatch<GtkShell1, ()> for Server {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<GtkShell1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ()).capabilities(SHOWS_MENUS);
    }

    fn can_view(client: Client, _: &()) -> bool {
        is_libreoffice(&client)
    }
}

impl Dispatch<GtkShell1, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &GtkShell1,
        request: gtk_shell1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use gtk_shell1::Request::GetGtkSurface;
        if let GetGtkSurface {
            gtk_surface,
            surface,
        } = request
        {
            init.init(gtk_surface, surface);
        }
    }
}

impl Dispatch<gtk_surface1::GtkSurface1, WlSurface> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &gtk_surface1::GtkSurface1,
        request: gtk_surface1::Request,
        surface: &WlSurface,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let gtk_surface1::Request::SetDbusProperties {
            menubar_path,
            window_object_path,
            application_object_path,
            unique_bus_name,
            ..
        } = request
        {
            let Some(state) = server.surfaces.get_mut(&surface.id()) else {
                return;
            };
            state.menus = unique_bus_name.zip(menubar_path).map(|(service, bar)| {
                let app = application_object_path.unwrap_or_default();
                Source::gtk(service, bar, app, window_object_path.unwrap_or_default())
            });
            server.stale_layout = true;
        }
    }
}
