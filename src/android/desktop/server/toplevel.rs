//! `xdg_toplevel`: the windows of Linux apps.

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use egui::{emath::TSTransform, pos2, vec2, Rect, Vec2};
use wayland_protocols::xdg::{
    activation::v1::server::{
        xdg_activation_token_v1::{self, XdgActivationTokenV1},
        xdg_activation_v1::{self, XdgActivationV1},
    },
    decoration::zv1::server::{
        zxdg_decoration_manager_v1::{self, ZxdgDecorationManagerV1},
        zxdg_toplevel_decoration_v1::{self, Mode, ZxdgToplevelDecorationV1},
    },
    shell::server::{
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::{self, State, WmCapabilities, XdgToplevel},
        xdg_wm_base::{self, XdgWmBase},
    },
};
use wayland_protocols_misc::server_decoration::server::{
    org_kde_kwin_server_decoration::{self, OrgKdeKwinServerDecoration},
    org_kde_kwin_server_decoration_manager::{
        self, Mode as DefaultMode, OrgKdeKwinServerDecorationManager,
    },
};
use wayland_server::{
    backend::{ClientId, ObjectId},
    protocol::wl_surface::WlSurface,
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use super::{
    popup::Positioner,
    surface::{rect, Buffer, Role},
    Server,
};
use crate::android::desktop::{
    capture::View,
    windows::{Content, Edges, Grab, Placement, Window, WindowId},
};

const USED: &str = "The surface is used already";
/// How long the screen waits for a window to draw at its new size.
const PATIENCE: Duration = Duration::from_millis(400);

pub struct Toplevel {
    pub surface: WlSurface,
    xdg_surface: XdgSurface,
    toplevel: XdgToplevel,
    /// The last size and states it was asked for, and how many pixels its points have.
    sent: Option<(Vec2, Vec<State>, f32)>,
    resize: Option<Resize>,
}

/// It was asked for another size.
#[derive(Clone)]
struct Resize {
    serial: u32,
    /// Since when it is behind: from before this one, if it hadn't drawn at the last size yet.
    since: Instant,
    /// How large it was until then, and what filled it.
    size: Vec2,
    filled: Option<(ObjectId, (i32, i32))>,
}

impl Toplevel {
    pub fn close(&self) {
        self.toplevel.close();
    }
}

impl Server {
    /// The part of the surface that counts as the window.
    pub fn geometry(&self, surface: &WlSurface) -> Rect {
        let Some(state) = self.surfaces.get(&surface.id()) else {
            return Rect::ZERO;
        };
        state
            .geometry
            .unwrap_or(Rect::from_min_size(pos2(0.0, 0.0), state.size))
    }

    /// Until when to show a window as it was, because it still draws at its new size. One that is
    /// too slow isn't waited for again until it has caught up.
    pub fn waits_until(&self, window: &Window) -> Option<Instant> {
        let Content::Client(client) = &window.content else {
            return None;
        };
        let until = client.resize.as_ref()?.since + PATIENCE;
        (!self.is_held(window) && until > Instant::now() && !self.has_resized(client))
            .then_some(until)
    }

    /// Firefox answers with its background first and the X server with its old picture, stretched.
    /// So what filled the window before has to do so again, with other pixels.
    pub fn has_resized(&self, client: &Toplevel) -> bool {
        let Some(last) = &client.resize else {
            return true;
        };
        let size = self.geometry(&client.surface).size();
        let filled = last.filled.as_ref();
        let fills = filled.is_none_or(|(id, before)| {
            let surface = self.surfaces.get(id);
            surface.is_none_or(|it| it.fills(size) && it.pixels != *before)
        });
        self.acknowledged(client) >= Some(last.serial) && (fills || size == last.size)
    }

    /// The last of our answers it has drawn for.
    fn acknowledged(&self, client: &Toplevel) -> Option<u32> {
        self.surfaces.get(&client.surface.id())?.xdg_configured
    }

    /// The topmost surface that is as large as the window, and its pixels.
    fn filling(&self, window: &WlSurface) -> Option<(ObjectId, (i32, i32))> {
        let size = self.geometry(window).size();
        let mut top = None;
        self.visit(window, TSTransform::IDENTITY, &mut |id, surface, _| {
            if surface.fills(size) {
                top = Some((id.id(), surface.pixels));
            }
        });
        top
    }

    /// Tell a client how large its window should be and what state it is in, if that changed.
    pub fn configure(&mut self, id: WindowId) {
        let focused = self.focus == Some(id);
        let Some(window) = self.find(id) else { return };
        let Content::Client(client) = &window.content else {
            return;
        };
        let acknowledged = self.acknowledged(client);
        if acknowledged.is_none() {
            return;
        }
        let version = client.toplevel.version();
        let moves = matches!(self.grab, Some(Grab::Move { .. }));
        let resizes = self.is_held(window) && !moves;
        let mut states = Vec::new();
        if focused {
            states.push(State::Activated);
        }
        match window.placement {
            Placement::Floating => {}
            Placement::Maximized => states.push(State::Maximized),
            Placement::Fullscreen => states.push(State::Fullscreen),
            Placement::Half { .. } | Placement::Quarter { .. } if version >= 2 => states.extend([
                State::TiledLeft,
                State::TiledRight,
                State::TiledTop,
                State::TiledBottom,
            ]),
            Placement::Half { .. } | Placement::Quarter { .. } => states.push(State::Maximized),
        }
        if resizes {
            states.push(State::Resizing);
        }
        let is_seen = window.is_open() && self.is_watched(View::Window(id));
        if window.mapped && !window.is_shown(self) && !is_seen && version >= 6 {
            states.push(State::Suspended);
        }
        let size = window.wanted_size(self).unwrap_or_default().round();
        let scale = window.scale(self);
        let new = Some((size, states, scale));
        // Asking for more sizes than it can draw at would only pile up.
        let waits = |last: &Resize| acknowledged < Some(last.serial);
        if client.sent == new || (resizes && client.resize.as_ref().is_some_and(waits)) {
            return;
        }
        if client.sent.as_ref().is_none_or(|it| it.2 != scale) {
            for surface in self.surfaces.values().map(|it| &it.id) {
                if self.window_of_surface(surface) == Some(id) {
                    self.announce_scale(surface);
                }
            }
        }
        let resized = client.sent.as_ref().is_none_or(|(last, ..)| *last != size);
        let resize = resized.then(|| match &client.resize {
            Some(last) if !self.has_resized(client) => last.clone(),
            _ => Resize {
                serial: 0,
                since: Instant::now(),
                size: self.geometry(&client.surface).size(),
                filled: self.filling(&client.surface),
            },
        });
        // Firefox often takes another size than it was asked for. It only keeps that if told so.
        let floats = window.placement == Placement::Floating && size != Vec2::ZERO;
        let size = match &resize {
            None if floats && self.has_resized(client) => self.geometry(&client.surface).size(),
            _ => size,
        };
        let serial = self.serial();
        let Some(client) = self.toplevel(id) else {
            return;
        };
        let states = new.iter().flat_map(|(_, states, _)| states);
        let states = states.flat_map(|state| (*state as u32).to_ne_bytes());
        client
            .toplevel
            .configure(size.x as i32, size.y as i32, states.collect());
        client.xdg_surface.configure(serial);
        client.sent = new;
        if let Some(resize) = resize {
            client.resize = Some(Resize { serial, ..resize });
        }
    }

    /// The client committed the surface of this window.
    pub(super) fn commit_window(&mut self, id: WindowId) {
        let Some(window) = self.find(id) else { return };
        let Content::Client(client) = &window.content else {
            return;
        };
        let (surface, mapped) = (client.surface.clone(), window.mapped);
        let room = self.screen(window.screen).work_area().size();
        let geometry = self.geometry(&surface).size() * window.shrink(self);
        let Some(state) = self.surfaces.get_mut(&surface.id()) else {
            return;
        };
        let has_pixels = state.has_pixels();
        if !has_pixels && state.xdg_configured.is_none() {
            // The first commit asks which size to draw at.
            state.xdg_configured = Some(0);
            if let Some(client) = self.toplevel(id) {
                if client.toplevel.version() >= 4 {
                    let bounds = room.round();
                    client
                        .toplevel
                        .configure_bounds(bounds.x as i32, bounds.y as i32);
                }
                if client.toplevel.version() >= 5 {
                    use WmCapabilities::{Fullscreen, Maximize, Minimize};
                    let all = [Maximize, Fullscreen, Minimize];
                    let all = all.iter().flat_map(|it| (*it as u32).to_ne_bytes());
                    client.toplevel.wm_capabilities(all.collect());
                }
            }
            return self.configure(id);
        }
        let picture = state.buffer.as_ref().and_then(Buffer::of);
        // The X server of another desktop opens its window long before that draws something. KWin
        // has a black pixel behind its picture.
        let empty = |it: &Buffer| it.width > 1 && it.is_black();
        let starts = self.is_guest && !mapped && picture.is_none_or(empty);
        let taken = mapped && !has_pixels;
        if taken {
            state.xdg_configured = None;
        }
        if let Some(client) = self.toplevel(id).filter(|_| taken) {
            client.sent = None;
            client.resize = None;
        }
        match (mapped, has_pixels) {
            (false, true) if starts => {}
            (false, true) => self.map(id, geometry),
            (true, false) => self.unmap(id),
            (true, true) => {
                let too_large = self.fit(id, geometry);
                if let Some(client) = self.toplevel(id).filter(|_| too_large) {
                    // Off the edges again, some apps rather take the size they had before.
                    client.sent = None;
                }
                self.configure(id);
            }
            (false, false) => {}
        }
    }

    /// If a client owns the window.
    fn toplevel(&mut self, id: WindowId) -> Option<&mut Toplevel> {
        match &mut self.window(id)?.content {
            Content::Client(client) => Some(client),
            Content::App(_) => None,
        }
    }

    fn window_of(&self, toplevel: &XdgToplevel) -> Option<WindowId> {
        let owns = |content: &Content| match content {
            Content::Client(client) => client.toplevel == *toplevel,
            Content::App(_) => false,
        };
        let window = self.windows.iter().find(|it| owns(&it.content));
        window.map(|window| window.id)
    }

    pub fn window_of_surface(&self, surface: &WlSurface) -> Option<WindowId> {
        let root = self.root(surface);
        if let Some(popup) = self.popups.iter().find(|it| it.surface == root) {
            return self.window_of_surface(&popup.parent);
        }
        match self.surfaces.get(&root.id()).map(|it| &it.role) {
            Some(Role::Window(window)) => Some(*window),
            _ => None,
        }
    }
}

impl Dispatch<XdgWmBase, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        shell: &XdgWmBase,
        request: xdg_wm_base::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_wm_base::Request::GetXdgSurface { id, surface } => {
                init.init(id, surface);
                server.answered(shell);
            }
            xdg_wm_base::Request::Pong { .. } => server.answered(shell),
            xdg_wm_base::Request::CreatePositioner { id } => {
                init.init(id, Mutex::new(Positioner::default()));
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
            xdg_surface::Request::GetToplevel { id } => {
                let window = server.new_window(Content::Client(Toplevel {
                    surface: surface.clone(),
                    xdg_surface: xdg_surface.clone(),
                    toplevel: init.init(id, ()),
                    sent: None,
                    resize: None,
                }));
                if !server.set_role(surface, Role::Window(window)) {
                    xdg_surface.post_error(xdg_wm_base::Error::Role, USED);
                }
                if server.is_guest {
                    server.place(window, Placement::Fullscreen);
                }
            }
            xdg_surface::Request::GetPopup {
                id,
                parent,
                positioner,
            } => {
                let popup = init.init(id, surface.clone());
                let parent = parent.and_then(|it| it.data::<WlSurface>().cloned());
                let (Some(parent), Some(positioner)) = (parent, Positioner::of(&positioner)) else {
                    return popup.popup_done();
                };
                // This also keeps a popup from being its own parent.
                let parent_is = server.surfaces.get(&parent.id()).map(|it| &it.role);
                if !matches!(parent_is, Some(Role::Window(_) | Role::Popup)) {
                    let error = xdg_wm_base::Error::InvalidPopupParent;
                    return xdg_surface.post_error(error, "The parent is no window");
                }
                if !server.set_role(surface, Role::Popup) {
                    return xdg_surface.post_error(xdg_wm_base::Error::Role, USED);
                }
                server.open_popup(surface, xdg_surface, popup, parent, positioner);
            }
            xdg_surface::Request::SetWindowGeometry {
                x,
                y,
                width,
                height,
            } => {
                if let Some(state) = server.surfaces.get_mut(&surface.id()) {
                    state.pending.geometry = Some(rect(x, y, width, height));
                }
            }
            xdg_surface::Request::AckConfigure { serial } => {
                if let Some(state) = server.surfaces.get_mut(&surface.id()) {
                    state.pending.xdg_configured = Some(serial);
                }
            }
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
        let Some(id) = server.window_of(toplevel) else {
            return;
        };
        let parent = match &request {
            xdg_toplevel::Request::SetParent {
                parent: Some(parent),
            } => server.window_of(parent),
            _ => None,
        };
        let Some(window) = server.window(id) else {
            return;
        };
        let size = |width: i32, height: i32| vec2(width as f32, height as f32);
        use xdg_toplevel::Request;
        match request {
            Request::SetTitle { title } => window.title = title,
            Request::SetAppId { app_id } => window.app_id = app_id,
            // `Server::main_window` relies on the order.
            Request::SetParent { .. } => window.parent = parent.filter(|it| *it < id),
            Request::SetMinSize { width, height } => window.min_size = size(width, height),
            Request::SetMaxSize { width, height } => window.max_size = size(width, height),
            _ if server.is_guest => return,
            Request::Move { .. } => return server.start_move(id),
            Request::Resize { edges, .. } => {
                return server.start_resize(id, Edges::from_wayland(edges.into()));
            }
            Request::SetMaximized => server.place(id, Placement::Maximized),
            Request::UnsetMaximized => server.unplace(id, Placement::Maximized),
            Request::SetFullscreen { output } => {
                let screen = output.and_then(|it| server.screen_of_output(&it));
                let screen = screen.map(|it| (it.id, it.space));
                let now = server.find(id).map(|it| it.screen);
                if let Some(to) = screen.filter(|it| Some(it.0) != now) {
                    server.move_to(id, to);
                }
                server.place(id, Placement::Fullscreen);
            }
            Request::UnsetFullscreen => server.unplace(id, Placement::Fullscreen),
            Request::SetMinimized => server.minimize(id),
            _ => return,
        }
        server.stale_layout = true;
    }

    fn destroyed(server: &mut Self, _: ClientId, toplevel: &XdgToplevel, _: &()) {
        let Some(id) = server.window_of(toplevel) else {
            return;
        };
        if let Some(surface) = server.toplevel(id).map(|it| it.surface.clone()) {
            server.end_role(&surface);
        }
        server.remove(id);
    }
}

impl Dispatch<ZxdgDecorationManagerV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &ZxdgDecorationManagerV1,
        request: zxdg_decoration_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use zxdg_decoration_manager_v1::Request::GetToplevelDecoration;
        if let GetToplevelDecoration { id, toplevel } = request {
            if let Some(window) = server.window_of(&toplevel) {
                let decoration = init.init(id, window);
                server.decorate(&decoration, window, true);
            }
        }
    }
}

impl Server {
    /// Whether to draw a title bar for it. Most clients answer to only one of the two protocols
    /// about that, and those that know neither draw their own.
    fn decorate(&mut self, decoration: &ZxdgToplevelDecorationV1, id: WindowId, decorated: bool) {
        let Some(client) = self.toplevel(id) else {
            return;
        };
        // It waits for an answer, even if nothing changed.
        client.sent = None;
        let surface = client.surface.id();
        if let Some(surface) = self.surfaces.get_mut(&surface) {
            surface.decorated = decorated;
        }
        decoration.configure(if decorated {
            Mode::ServerSide
        } else {
            Mode::ClientSide
        });
        self.configure(id);
        self.stale_layout = true;
    }
}

impl Dispatch<ZxdgToplevelDecorationV1, WindowId> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        decoration: &ZxdgToplevelDecorationV1,
        request: zxdg_toplevel_decoration_v1::Request,
        window: &WindowId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use zxdg_toplevel_decoration_v1::Request::{SetMode, UnsetMode};
        let decorated = match request {
            SetMode { mode } => mode != WEnum::Value(Mode::ClientSide),
            UnsetMode => true,
            _ => return,
        };
        server.decorate(decoration, *window, decorated);
        // A new X11 window as large as the screen comes as a full-screen one, which one can't leave
        // by touch. Games want no title bar.
        let is_large = |it: &&Window| !it.mapped && it.placement == Placement::Fullscreen;
        let window = server.find(*window).filter(is_large);
        if let Some(id) = window.filter(|it| decorated && it.is_x11()).map(|it| it.id) {
            server.place(id, Placement::Maximized);
        }
    }
}

/// The one GTK knows.
impl GlobalDispatch<OrgKdeKwinServerDecorationManager, ()> for Server {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<OrgKdeKwinServerDecorationManager>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let manager = init.init(resource, ());
        manager.default_mode(DefaultMode::Server);
    }
}

impl Dispatch<OrgKdeKwinServerDecorationManager, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &OrgKdeKwinServerDecorationManager,
        request: org_kde_kwin_server_decoration_manager::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let org_kde_kwin_server_decoration_manager::Request::Create { id, surface } = request {
            init.init(id, surface);
        }
    }
}

impl Dispatch<OrgKdeKwinServerDecoration, WlSurface> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        decoration: &OrgKdeKwinServerDecoration,
        request: org_kde_kwin_server_decoration::Request,
        surface: &WlSurface,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use org_kde_kwin_server_decoration::{Mode, Request::RequestMode};
        if let RequestMode {
            mode: WEnum::Value(mode),
        } = request
        {
            decoration.mode(mode);
            if let Some(surface) = server.surfaces.get_mut(&surface.id()) {
                surface.decorated = mode == Mode::Server;
            }
            server.stale_layout = true;
        }
    }
}

impl Dispatch<XdgActivationV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &XdgActivationV1,
        request: xdg_activation_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_activation_v1::Request::GetActivationToken { id } => {
                init.init(id, ());
            }
            xdg_activation_v1::Request::Activate { surface, .. } => {
                let window = server.window_of_surface(&surface);
                // KDE's apps do that when they start, also when they were minimized before.
                let stays = |id| server.find(id).is_some_and(|it| it.minimized);
                if let Some(id) = window.filter(|id| !server.places.is_reopening() || !stays(*id)) {
                    server.raise(id);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgActivationTokenV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        token: &XdgActivationTokenV1,
        request: xdg_activation_token_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let xdg_activation_token_v1::Request::Commit = request {
            token.done(format!("localdesktop-{}", server.serial()));
        }
    }
}
