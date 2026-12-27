//! Whether apps still answer.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use wayland_protocols::xdg::shell::server::xdg_wm_base::XdgWmBase;
use wayland_server::{backend::ClientId, protocol::wl_surface::WlSurface, Resource};

use super::Server;
use crate::android::desktop::windows::{Content, Window};

/// An app that doesn't answer for this long hangs.
const PATIENCE: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct Pings(HashMap<ClientId, Ping>);

struct Ping {
    shell: XdgWmBase,
    /// How long it has to answer, if it was asked.
    until: Option<Instant>,
    hangs: bool,
}

fn client(surface: &WlSurface) -> Option<ClientId> {
    surface.client().map(|it| it.id())
}

impl Server {
    /// The app is there, or has answered.
    pub(super) fn answered(&mut self, shell: &XdgWmBase) {
        let Some(client) = shell.client() else {
            return;
        };
        let ping = Ping {
            shell: shell.clone(),
            until: None,
            hangs: false,
        };
        let old = self.pings.0.insert(client.id(), ping);
        self.stale_layout |= old.is_some_and(|it| it.hangs);
    }

    /// The user wants something of the app: it has to answer now.
    pub fn ping(&mut self, surface: &WlSurface) {
        let serial = self.serial();
        let ping = client(surface).and_then(|it| self.pings.0.get_mut(&it));
        if let Some(ping) = ping.filter(|it| it.until.is_none() && !it.hangs) {
            ping.shell.ping(serial);
            ping.until = Some(Instant::now() + PATIENCE);
        }
    }

    pub fn hangs(&self, window: &Window) -> bool {
        let Content::Client(it) = &window.content else {
            return false;
        };
        let ping = client(&it.surface).and_then(|it| self.pings.0.get(&it));
        ping.is_some_and(|it| it.hangs)
    }

    /// Give the app as much time again.
    pub fn wait_for(&mut self, surface: &WlSurface) {
        if let Some(ping) = client(surface).and_then(|it| self.pings.0.get_mut(&it)) {
            (ping.until, ping.hangs) = (Some(Instant::now() + PATIENCE), false);
        }
    }

    /// Returns when the next app has had its time.
    pub fn check_pings(&mut self) -> Option<Instant> {
        let now = Instant::now();
        self.pings.0.retain(|_, it| it.shell.is_alive());
        for ping in self.pings.0.values_mut() {
            if ping.until.is_some_and(|it| it <= now) {
                (ping.until, ping.hangs) = (None, true);
                self.stale_layout = true;
            }
        }
        self.pings.0.values().filter_map(|it| it.until).min()
    }
}
