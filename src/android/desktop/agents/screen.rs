//! The screen that only an agent has: a second compositor, whose windows the user can watch in one
//! of ours.

use std::{
    fs::{create_dir_all, write},
    io::{Error, Result},
    os::fd::AsFd,
    time::{Duration, Instant},
};

use egui::{
    emath::TSTransform, vec2, Align, Align2, Color32, Event, Layout, Pos2, Rect, TextureId, Ui,
    UiBuilder, Vec2,
};
use wayland_server::{
    protocol::{wl_pointer::AxisSource, wl_surface::WlSurface},
    Display, ListeningSocket,
};

use super::{
    mcp::{folder, name},
    Hands,
};
use crate::{
    android::desktop::{
        accept,
        apps::App,
        capture::View,
        cursor::quad,
        keys::ESCAPE,
        processes,
        render::{Renderer, Shot},
        server::{Drag, Screen, Seat, Server, PHONE},
        session,
        settings::Settings,
        shell::{
            agents::pointer,
            layout::{Chrome, TOOLBAR},
            Shared,
        },
        wake_for,
        windows::{Content, Target, WindowId},
        EVENTS, HIDDEN_FRAME, REACH,
    },
    core::config::arch_fs_root,
};

const SIZE: [i32; 2] = [1280, 800];
/// Between the frames of its apps, while someone looks.
const FRAME: Duration = Duration::from_millis(16);
/// What every process on it has in its environment, with the name of the agent.
const TAG: &str = "LOCALDESKTOP_SCREEN";

pub struct OwnScreen {
    agent: u32,
    name: String,
    color: Color32,
    display: Display<Server>,
    listener: ListeningSocket,
    pub server: Server,
    /// When its apps were told last that they may draw.
    framed_at: Instant,
    /// When the agent clicked last.
    clicked: Option<Instant>,
    /// Where the user watches it.
    pub window: Option<WindowId>,
    /// Something was moved, not only drawn.
    pub is_stale: bool,
    is_over: bool,
}

impl OwnScreen {
    pub fn new(agent: u32, title: &str, color: Color32, settings: &Settings) -> Result<Self> {
        let (folder, tag) = (folder(agent), name(agent));
        let path = format!("{}{folder}", arch_fs_root());
        create_dir_all(&path)?;
        let display = Display::new().map_err(Error::other)?;
        display.handle().set_default_max_buffer_size(EVENTS);
        let seat = Seat::new(settings);
        let mut server = Server::new(display.handle(), seat, false, true);
        server.set_screens(vec![screen(SIZE)]);
        let listener = ListeningSocket::bind_absolute(format!("{path}/wayland").into());
        // Far from those that other X servers take.
        let x11 = 9 + agent;
        write(
            format!("{path}/env"),
            format!(
                "export WAYLAND_DISPLAY={folder}/wayland DISPLAY=:{x11} {TAG}={tag} \
                 DBUS_SESSION_BUS_ADDRESS=unix:path={folder}/bus PULSE_SINK=agents\n"
            ),
        )?;
        session::run(&format!(
            ". {folder}/env
            rm -f {folder}/bus /tmp/.X{x11}-lock /tmp/.X11-unix/X{x11}
            dbus-daemon --session --address=\"$DBUS_SESSION_BUS_ADDRESS\" --nofork --nopidfile &
            xwayland-satellite :{x11} &"
        ));
        Ok(Self {
            agent,
            name: title.into(),
            color,
            display,
            listener: listener.map_err(Error::other)?,
            server,
            framed_at: Instant::now(),
            clicked: None,
            window: None,
            is_stale: true,
            is_over: false,
        })
    }

    pub fn resize(&mut self, size: [i32; 2]) {
        let resized = self.server.set_screens(vec![screen(size)]);
        self.server.arrange(&resized);
    }

    /// By the user or by those in a call. `all_shown`: see `Shell::shows_all_windows`.
    pub fn is_watched(&self, desktop: &Server, all_shown: bool) -> bool {
        self.window.is_some_and(|window| {
            let mut shown = desktop.shown_windows();
            all_shown || desktop.is_watched(View::Window(window)) || shown.any(|it| it.id == window)
        })
    }

    /// Its part of the main loop. Returns when to call this again, if nothing else happens.
    /// `desktop` is the one of the user.
    pub fn idle(
        &mut self,
        desktop: &mut Server,
        renderer: &mut Renderer,
        is_used: bool,
        is_watched: bool,
    ) -> Option<Instant> {
        accept(&self.listener, &self.display);
        if let Err(error) = self.display.dispatch_clients(&mut self.server) {
            log::error!("Failed to dispatch the clients of an agent: {error}");
        }
        let hang = self.server.check_pings();
        if std::mem::take(&mut self.server.stale_layout) {
            self.server.changed_at = Instant::now();
            self.server.closed.clear();
            self.hover();
            self.is_stale = true;
        }
        for id in self.server.new_pictures(wake_for) {
            if let Some(surface) = self.server.surfaces.get_mut(&id) {
                let old = surface.picture;
                renderer.upload(surface);
                self.is_stale |= surface.picture != old;
                if is_watched {
                    desktop.mark_stale(self.window);
                    desktop.changed(|it| self.window.map(View::Window) == Some(it));
                }
            }
        }
        desktop
            .dropped_pictures
            .append(&mut self.server.dropped_pictures);
        // Never none, or an app that waits for it hangs.
        let pause = match is_used || is_watched {
            true => FRAME,
            false => HIDDEN_FRAME,
        };
        let mut frame = Some(self.framed_at + pause).filter(|_| self.server.awaits_frame());
        if frame.take_if(|it| *it <= Instant::now()).is_some() {
            self.server.frame_done(|_: &Server, _: &WlSurface| true);
            self.framed_at = Instant::now();
        }
        if let Err(error) = self.display.flush_clients() {
            log::warn!("Failed to flush the clients of an agent: {error}");
        }
        wake_for(self.listener.as_fd());
        wake_for(self.display.backend().poll_fd());
        let windows = self.server.windows.iter();
        let resized = windows.filter_map(|it| self.server.waits_until(it)).min();
        [hang, frame, resized].into_iter().flatten().min()
    }

    /// What its windows look like, from bottom to top: textures, where they are, and which part.
    fn pictures(&self) -> Vec<(TextureId, Rect, Rect)> {
        let mut all = Vec::new();
        for window in self.server.shown_windows() {
            let Content::Client(client) = &window.content else {
                continue;
            };
            let place = self.server.to_screen(&client.surface);
            let content = place.map(|it| (&client.surface, it)).into_iter();
            for (root, place) in content.chain(self.server.popups_of(window.id)) {
                self.server.visit(root, place, &mut |_, surface, place| {
                    if let Some(picture) = surface.picture {
                        let rect = place * Rect::from_min_size(Pos2::ZERO, surface.size);
                        all.push((picture.texture, rect, surface.uv()));
                    }
                });
            }
        }
        all
    }

    pub fn shoot(&self, renderer: &mut Renderer) -> Shot {
        let screen = &self.server.screens[0];
        let pictures = self.pictures().into_iter();
        let shapes: Vec<_> = pictures
            .map(|(texture, rect, uv)| quad(texture, rect, uv, screen.rect()))
            .collect();
        let [width, height] = [screen.width, screen.height].map(|it| it as u32);
        renderer.shoot(&shapes, None, [width, height], 1.0)
    }

    /// Let go of everything, without dropping what is dragged.
    pub fn release(&mut self) {
        self.server.cancel_drag();
        let seat = &self.server.seat;
        let (buttons, keys) = (seat.buttons.clone(), seat.keys.clone());
        buttons.into_iter().for_each(|it| self.button(it, false));
        keys.into_iter().for_each(|it| self.key(it, false));
    }

    /// Its window closes, and its pictures go away with those of `desktop`.
    pub fn end(&mut self, desktop: &mut Server) {
        self.is_over = true;
        let surfaces = self.server.surfaces.values_mut();
        let pictures = surfaces.filter_map(|it| it.picture.take());
        let dropped = &mut desktop.dropped_pictures;
        dropped.extend(pictures.map(|it| it.texture));
        dropped.append(&mut self.server.dropped_pictures);
    }

    /// Find out what is under the pointer.
    fn hover(&mut self) {
        let server = &mut self.server;
        let at = server.seat.pointer;
        if server.data.drag.as_ref().is_some_and(Drag::is_held) {
            server.drag_over(server.target_at(at, 0.0));
        } else if server.grab.is_some() {
            server.hover(None);
        } else if server.seat.buttons.is_empty() {
            server.hover(match server.target_at(at, REACH) {
                Target::Client(_, surface, place) => Some((surface, place)),
                _ => None,
            });
        }
    }
}

impl Hands for OwnScreen {
    fn server(&mut self) -> &mut Server {
        &mut self.server
    }

    fn move_to(&mut self, at: Pos2) {
        self.is_stale = true;
        let by = at - self.server.seat.pointer;
        if !self.server.seat.is_locked() {
            self.server.seat.pointer = self.server.reach(at);
            self.hover();
            if self.server.grab.is_some() {
                self.server.drag();
            }
        }
        self.server.send_motion(by);
    }

    fn button(&mut self, button: u32, pressed: bool) {
        let server = &mut self.server;
        if server.seat.buttons.contains(&button) == pressed {
            return;
        }
        let mut grabbed = false;
        if pressed {
            self.clicked = Some(Instant::now());
            self.is_stale = true;
            server.seat.buttons.push(button);
            server.end_drag(false);
            if server.seat.buttons.len() == 1 {
                match server.target_at(server.seat.pointer, REACH) {
                    Target::Client(window, surface, _) => {
                        server.close_popups(Some(&surface));
                        if server.focus != Some(window) {
                            server.raise(window);
                        }
                    }
                    _ => server.close_popups(None),
                }
            }
        } else {
            server.seat.buttons.retain(|it| *it != button);
            grabbed = server.grab.is_some();
            if grabbed {
                server.drop_grab();
            }
            if server.data.drag.is_some() {
                server.drop_dragged();
            }
        }
        if !grabbed {
            server.send_button(button, pressed);
        }
        self.hover();
    }

    fn key(&mut self, scancode: u32, pressed: bool) {
        let server = &mut self.server;
        if server.seat.keys.contains(&scancode) == pressed {
            return;
        }
        match pressed {
            true => server.seat.keys.push(scancode),
            false => server.seat.keys.retain(|it| *it != scancode),
        }
        let modified = server.seat.keyboard.press(scancode, pressed);
        if pressed && scancode == ESCAPE && server.data.drag.is_some() {
            server.cancel_drag();
        }
        server.send_key(scancode, pressed);
        if modified {
            server.send_modifiers();
        }
    }

    fn scroll(&mut self, by: Vec2) {
        self.server.send_scroll(AxisSource::Wheel, by);
    }

    fn pinch(&mut self, by: f32) {
        self.server.send_pinch(by);
        self.server.end_pinch();
    }

    fn ours(&mut self) -> Option<&mut Vec<Event>> {
        None
    }
}

impl App for OwnScreen {
    fn ui(&mut self, ui: &mut Ui, shared: &mut Shared, chrome: Chrome) {
        let all = ui.max_rect();
        let (mut row, room) = all.split_top_bottom_at_y(all.top() + TOOLBAR);
        row.min.x += chrome.left + 16.0;
        row.max.x -= chrome.right + 12.0;
        let layout = Layout::right_to_left(Align::Center);
        let mut toolbar = ui.new_child(UiBuilder::new().max_rect(row).layout(layout));
        toolbar.spacing_mut().interact_size.y = 36.0;
        if toolbar.button("Stop").clicked() {
            shared.agents.stop(self.agent);
            toolbar.ctx().request_repaint();
        }
        let left = Layout::left_to_right(Align::Center);
        toolbar.with_layout(left, |ui| ui.heading(&self.name));

        let size = self.server.screens[0].size();
        let part = (room.size() / size).min_elem();
        let rect = Align2::CENTER_CENTER.align_size_within_rect(size * part, room);
        let place = TSTransform::new(rect.min.to_vec2(), part);
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, 0.0, Color32::BLACK);
        for (texture, at, uv) in self.pictures() {
            painter.image(texture, place * at, uv, Color32::WHITE);
        }
        let at = place * self.server.seat.pointer;
        pointer(&painter, at, &self.name, self.color, self.clicked);
    }

    fn title(&self) -> String {
        self.name.clone()
    }

    fn is_done(&self) -> bool {
        self.is_over
    }

    fn size(&self) -> Vec2 {
        self.server.screens[0].size() / 2.0 + vec2(0.0, TOOLBAR)
    }
}

fn screen([width, height]: [i32; 2]) -> Screen {
    Screen::new(PHONE, "your screen".into(), (width, height), 1.0)
}

/// End what still runs on the screen of an agent.
pub fn end_programs(agent: u32) {
    processes::end_all(&format!("{TAG}={}", name(agent)));
}
