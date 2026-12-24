//! Opens, places, moves and closes windows, those of Linux apps and our own alike.

use std::{cell::RefCell, rc::Rc};

use egui::{emath::TSTransform, pos2, vec2, Pos2, Rect, Vec2};
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::Resource;

use super::{
    apps::App,
    server::{Server, Toplevel},
};

pub type WindowId = u64;

pub const TITLE_BAR: f32 = 32.0;
const SMALLEST: Vec2 = vec2(200.0, 120.0);
/// How close to the edge of the screen a window must be dragged to fill it, or a part of it.
const SNAP: f32 = 14.0;
/// How far from a corner of the screen that is a quarter of it.
const SNAP_CORNER: f32 = 120.0;
/// Windows don't fit next to each other on less.
pub const NARROW: f32 = 720.0;
/// How much of a window stays on the screen, to drag it back.
const IN_SIGHT: f32 = 200.0;
/// The height of the title bars of apps that draw their own.
const FOREIGN_BAR: f32 = 46.0;
/// How far a maximized window must be dragged to come off.
const PULL: f32 = 12.0;

pub enum Content {
    Client(Toplevel),
    App(Rc<RefCell<dyn App>>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    Floating,
    Maximized,
    Half {
        right: bool,
    },
    Quarter {
        right: bool,
        bottom: bool,
    },
    /// Over the bar and the dock too, without a title bar.
    Fullscreen,
}

impl Placement {
    pub fn fills_screen(self) -> bool {
        matches!(self, Self::Maximized | Self::Fullscreen)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edges {
    pub left: bool,
    pub top: bool,
    pub right: bool,
    pub bottom: bool,
}

impl Edges {
    /// From `xdg_toplevel::ResizeEdge`.
    pub fn from_wayland(edges: u32) -> Self {
        Self {
            top: edges & 1 != 0,
            bottom: edges & 2 != 0,
            left: edges & 4 != 0,
            right: edges & 8 != 0,
        }
    }
}

pub struct Window {
    pub id: WindowId,
    pub content: Content,
    pub title: String,
    pub app_id: String,
    pub parent: Option<WindowId>,
    /// It has something to show.
    pub mapped: bool,
    pub minimized: bool,
    pub placement: Placement,
    /// Before it went full screen.
    previous: Placement,
    /// Where it is while it floats, with its title bar.
    floating: Rect,
    /// Where it was before the screen became too small for it.
    home: Option<Rect>,
    /// The size of the content we asked a client for. Without one, it chooses.
    wanted: Option<Vec2>,
    pub min_size: Vec2,
    pub max_size: Vec2,
    /// The edges that were dragged last. The others stay in place when a client draws at another
    /// size.
    dragged: Edges,
}

/// What the pointer is doing to a window.
#[derive(Clone, Copy)]
pub enum Grab {
    Move {
        window: WindowId,
        /// Where in the window the pointer holds it.
        hold: Vec2,
        from: Pos2,
        /// Where letting go puts the window.
        snap: Option<Placement>,
    },
    Resize {
        window: WindowId,
        edges: Edges,
        frame: Rect,
        from: Pos2,
    },
}

/// What is under the pointer.
pub enum Target {
    Client(WindowId, WlSurface, TSTransform),
    /// Something we draw: a title bar, the edge of a window or an app of ours.
    Frame(WindowId),
    Nothing,
}

impl Window {
    pub fn title(&self) -> String {
        match &self.content {
            Content::App(app) => app.borrow().title(),
            Content::Client(_) => self.title.clone(),
        }
    }

    pub fn is_shown(&self) -> bool {
        self.mapped && !self.minimized
    }

    pub fn decorated(&self, server: &Server) -> bool {
        match &self.content {
            Content::App(_) => true,
            Content::Client(client) => {
                let surface = server.surfaces.get(&client.surface.id());
                surface.is_some_and(|surface| surface.decorated)
            }
        }
    }

    /// Whether we draw what is around it. Some apps draw a title bar, but no shadow.
    pub fn outlined(&self, server: &Server) -> bool {
        let Content::Client(client) = &self.content else {
            return true;
        };
        let size = server.geometry(&client.surface).size();
        let surface = server.surfaces.get(&client.surface.id());
        surface.is_some_and(|it| it.decorated || it.size == size)
    }

    pub fn title_bar(&self, server: &Server) -> f32 {
        match self.placement {
            Placement::Fullscreen => 0.0,
            _ => self.own_bar(server),
        }
    }

    /// The height of its title bar whenever it isn't full screen.
    fn own_bar(&self, server: &Server) -> f32 {
        let has_bar = match &self.content {
            Content::App(app) => app.borrow().color().is_some(),
            Content::Client(_) => self.decorated(server),
        };
        if has_bar {
            TITLE_BAR
        } else {
            0.0
        }
    }

    /// With its title bar, while Android's keyboard is away.
    pub fn rest_rect(&self, server: &Server) -> Rect {
        match self.placement {
            Placement::Floating => self.floating,
            placement => server.place_rect(placement),
        }
    }

    /// Where it is on the screen now, with its title bar.
    pub fn frame_rect(&self, server: &Server) -> Rect {
        self.rest_rect(server).translate(vec2(0.0, -server.pan))
    }

    pub fn content_rect(&self, server: &Server) -> Rect {
        let mut rect = self.frame_rect(server);
        rect.min.y += self.title_bar(server);
        rect
    }

    /// How much smaller a client's window is drawn, because it takes no size that fits its place.
    pub fn shrink(&self, server: &Server) -> f32 {
        let room = server.place_rect(self.placement).size() - vec2(0.0, self.title_bar(server));
        let part = (room / self.min_size.max(vec2(1.0, 1.0))).min_elem();
        if part >= 1.0 || matches!(self.content, Content::App(_)) {
            return 1.0;
        }
        // Clients can be told a scale in these steps, and then draw sharply at it.
        let steps = server.screen.scale * 120.0;
        (part * steps).floor().max(1.0) / steps
    }

    /// In the points of a client. `None` lets it choose.
    pub fn wanted_size(&self, server: &Server) -> Option<Vec2> {
        let size = match self.placement {
            Placement::Floating => self.wanted?,
            _ => self.content_rect(server).size(),
        };
        Some(size / self.shrink(server))
    }

    pub fn is_resizable(&self) -> bool {
        self.max_size == Vec2::ZERO || self.max_size != self.min_size
    }

    /// Fit into what the window allows, without a title bar.
    fn limit(&self, size: Vec2, server: &Server) -> Vec2 {
        let largest = |limit: f32| if limit > 0.0 { limit } else { f32::INFINITY };
        let max = vec2(largest(self.max_size.x), largest(self.max_size.y));
        let shrink = self.shrink(server);
        size.min(max * shrink)
            .max((self.min_size * shrink).max(SMALLEST))
    }
}

impl Server {
    pub fn window(&mut self, id: WindowId) -> Option<&mut Window> {
        self.windows.iter_mut().find(|it| it.id == id)
    }

    /// Like `window`, only to look at.
    pub fn find(&self, id: WindowId) -> Option<&Window> {
        self.windows.iter().find(|it| it.id == id)
    }

    pub fn focused_window(&self) -> Option<&Window> {
        self.find(self.focus?)
    }

    /// Where windows with this placement are.
    pub fn place_rect(&self, placement: Placement) -> Rect {
        let area = self.work_area();
        let half = |right: bool| {
            let (left, other) = area.split_left_right_at_x(area.center().x.round());
            if area.width() < NARROW {
                area
            } else if right {
                other
            } else {
                left
            }
        };
        match placement {
            Placement::Floating | Placement::Maximized => area,
            Placement::Fullscreen => self.screen.rect(),
            Placement::Half { right } => half(right),
            Placement::Quarter { right, bottom } => {
                let (top, other) = half(right).split_top_bottom_at_y(area.center().y.round());
                if bottom {
                    other
                } else {
                    top
                }
            }
        }
    }

    /// Where letting go of a dragged window puts it.
    fn snap(&self, at: Pos2) -> Option<Placement> {
        let area = self.work_area();
        let right = at.x >= area.right() - SNAP;
        if (right || at.x <= area.left() + SNAP) && area.width() >= NARROW {
            let bottom = at.y > area.bottom() - SNAP_CORNER;
            return Some(if bottom || at.y < area.top() + SNAP_CORNER {
                Placement::Quarter { right, bottom }
            } else {
                Placement::Half { right }
            });
        }
        (at.y <= area.top() + SNAP).then_some(Placement::Maximized)
    }

    /// The window a dialog belongs to in the end. A dialog is always newer than its parent.
    pub fn main_window(&self, id: WindowId) -> WindowId {
        let parent = self.find(id).and_then(|it| self.find(it.parent?));
        parent.map_or(id, |parent| self.main_window(parent.id))
    }

    pub fn is_fullscreen(&self) -> bool {
        let top = self.focused_window();
        top.is_some_and(|it| {
            it.placement == Placement::Fullscreen && self.waits_until(it).is_none()
        })
    }

    /// Not a dialog, which comes along with its parent.
    pub fn is_main(&self, window: &Window) -> bool {
        window.mapped && self.main_window(window.id) == window.id
    }

    /// All windows but dialogs, the oldest first.
    pub fn main_windows(&self) -> Vec<&Window> {
        let mut windows: Vec<_> = self.windows.iter().filter(|it| self.is_main(it)).collect();
        windows.sort_by_key(|it| it.id);
        windows
    }

    /// The one with the focus, or the one its dialog belongs to.
    pub fn front_window(&self) -> Option<&Window> {
        let focused = self.focused_window().filter(|it| it.is_shown())?;
        let main = self.main_window(focused.id);
        self.windows.iter().find(|it| it.id == main)
    }

    /// The popups of a window, bottom to top, and where they are on the screen.
    pub fn popups_of(
        &self,
        window: WindowId,
    ) -> impl DoubleEndedIterator<Item = (&WlSurface, TSTransform)> {
        self.popups
            .iter()
            .filter(move |it| self.window_of_surface(&it.surface) == Some(window))
            .filter_map(|it| Some((&it.surface, self.to_screen(&it.surface)?)))
    }

    /// The screen without the bar and the dock.
    pub fn work_area(&self) -> Rect {
        let mut area = self.screen.rect();
        area.min.y += self.panel;
        area.max.y -= self.dock;
        area
    }

    /// What Android's keyboard leaves of that.
    pub fn in_sight(&self) -> Rect {
        let mut area = self.work_area();
        let bottom = self.screen.size().y - self.covered;
        area.max.y = area.bottom().min(bottom);
        // A phone on its side has no room to spare, so the bar slides away.
        area.min.y -= (320.0 - bottom).clamp(0.0, self.panel);
        area
    }

    /// How far this has to move up to be in sight, if it did by `now` already. The upper end of
    /// what is too tall matters more.
    pub fn lift(&self, rect: Rect, now: f32) -> f32 {
        let area = self.in_sight();
        let most = (rect.top() - area.top()).min(self.covered);
        let up = now.max(rect.bottom() - area.bottom()).min(most);
        up.max(self.panel - area.top())
    }

    pub fn new_window(&mut self, content: Content) -> WindowId {
        self.last_window += 1;
        self.windows.push(Window {
            id: self.last_window,
            content,
            title: String::new(),
            app_id: String::new(),
            parent: None,
            mapped: false,
            minimized: false,
            placement: Placement::Floating,
            previous: Placement::Floating,
            floating: Rect::ZERO,
            home: None,
            wanted: None,
            min_size: Vec2::ZERO,
            max_size: Vec2::ZERO,
            dragged: Edges::default(),
        });
        self.last_window
    }

    pub fn open_app(&mut self, app_id: &str, app: Rc<RefCell<dyn App>>) -> WindowId {
        let size = app.borrow().size();
        let id = self.new_window(Content::App(app));
        if let Some(window) = self.window(id) {
            window.app_id = app_id.into();
            window.min_size = vec2(320.0, 240.0);
        }
        self.map(id, size);
        id
    }

    /// Show a new window, whose content has this size.
    pub fn map(&mut self, id: WindowId, content: Vec2) {
        let area = self.work_area();
        let others = self.windows.iter().filter(|it| it.is_shown()).count();
        let Some(window) = self.find(id) else { return };
        let bar = vec2(0.0, window.title_bar(self));
        let size = content + bar;
        let parent = window.parent.and_then(|it| self.find(it));
        let parent = parent.map(|it| it.rest_rect(self));
        // On a phone there is no room for windows side by side.
        let too_large = size.x > area.width() * 0.95 || size.y > area.height() * 0.95;
        let fills = window.placement == Placement::Floating
            && parent.is_none()
            && window.is_resizable()
            && (too_large || area.width() < NARROW || area.height() < 480.0);

        let asked = size;
        let size = if fills || window.placement != Placement::Floating {
            // Once it comes off the edges, there is some room around it.
            size.min(area.size() * 0.85).round()
        } else if window.is_resizable() {
            size.min(area.size())
        } else {
            size
        };
        let room = (area.size() - size).max(Vec2::ZERO);
        let step = match parent {
            Some(_) => Vec2::ZERO,
            None => Vec2::splat((others % 6) as f32 * 28.0),
        };
        let center = parent.unwrap_or(area).center();
        let corner = center - size / 2.0 + step;
        let corner = area.min + (corner - area.min).clamp(Vec2::ZERO, room);
        let corner = self.screen.snap(corner);
        if let Some(window) = self.window(id) {
            window.mapped = true;
            window.floating = Rect::from_min_size(corner, size);
            if fills {
                window.placement = Placement::Maximized;
            }
            if size != asked {
                window.wanted = Some(size - bar);
            }
        }
        self.raise(id);
    }

    /// The client took its content away.
    pub fn unmap(&mut self, id: WindowId) {
        if let Some(window) = self.window(id) {
            window.mapped = false;
        }
        self.pass_focus(id);
    }

    pub fn remove(&mut self, id: WindowId) {
        if let Some(index) = self.windows.iter().position(|it| it.id == id) {
            let window = self.windows.remove(index);
            if window.is_shown() {
                self.closed.push(window);
            }
        }
        self.pass_focus(id);
    }

    pub fn close(&mut self, id: WindowId) {
        match self.find(id).map(|it| &it.content) {
            Some(Content::Client(client)) => client.close(),
            Some(Content::App(app)) => {
                let may_close = app.borrow_mut().may_close();
                if may_close {
                    self.remove(id);
                } else {
                    self.raise(id);
                }
            }
            None => {}
        }
    }

    /// A client drew its window at this size. Returns whether it chose one there is no room for.
    pub(super) fn fit(&mut self, id: WindowId, content: Vec2) -> bool {
        let Some(window) = self.find(id) else {
            return false;
        };
        let size = content + vec2(0.0, window.title_bar(self));
        if window.placement != Placement::Floating || window.floating.size() == size {
            return false;
        }
        if let Some(window) = self.window(id) {
            let frame = &mut window.floating;
            if window.dragged.left {
                frame.min.x = frame.max.x - size.x;
            }
            if window.dragged.top {
                frame.min.y = frame.max.y - size.y;
            }
            frame.max = frame.min + size;
        }
        self.stale_layout = true;
        let area = self.work_area().size();
        let resizes = matches!(self.grab, Some(Grab::Resize { window, .. }) if window == id);
        size.max(area) != area && !resizes
    }

    /// Bring it to the front, with its parent and the dialogs it has open, and give it the keys.
    pub fn raise(&mut self, id: WindowId) {
        let main = self.main_window(id);
        let mut family = vec![main];
        let mut above = vec![id];
        let mut by_age: Vec<_> = self.windows.iter().map(|it| (it.id, it.parent)).collect();
        by_age.sort();
        for (id, parent) in by_age {
            for group in [&mut family, &mut above] {
                if parent.is_some_and(|it| group.contains(&it)) {
                    group.push(id);
                }
            }
        }
        for window in &mut self.windows {
            if family.contains(&window.id) {
                window.minimized = false;
            }
        }
        self.windows
            .sort_by_key(|it| (family.contains(&it.id), above.contains(&it.id)));
        self.focus_top();
        // The others are no longer suspended either.
        for id in family {
            self.configure(id);
        }
    }

    fn focus_top(&mut self) {
        let top = self.windows.iter().rev().find(|it| it.is_shown());
        self.set_focus(top.map(|it| it.id));
    }

    fn set_focus(&mut self, id: Option<WindowId>) {
        let old = std::mem::replace(&mut self.focus, id);
        if old != id {
            self.close_popups(None);
            for window in [old, id].into_iter().flatten() {
                self.configure(window);
            }
        }
        self.focus_keyboard();
        self.stale_layout = true;
    }

    /// This window is gone or hidden, so the next one gets the keys.
    fn pass_focus(&mut self, id: WindowId) {
        if self.grab.is_some_and(|grab| grab.window() == id) {
            self.grab = None;
        }
        if self.focus == Some(id) || self.focus.is_none() {
            self.focus_top();
        }
        self.stale_layout = true;
    }

    pub fn minimize(&mut self, id: WindowId) {
        let main = self.main_window(id);
        let family = self.windows.iter().map(|it| it.id);
        let family: Vec<_> = family.filter(|it| self.main_window(*it) == main).collect();
        for id in &family {
            if let Some(window) = self.window(*id) {
                window.minimized = true;
            }
            self.configure(*id);
        }
        for id in family {
            self.pass_focus(id);
        }
    }

    pub fn place(&mut self, id: WindowId, placement: Placement) {
        let Some(window) = self.find(id) else { return };
        let bar = window.own_bar(self);
        let has_drawn = match &window.content {
            Content::Client(client) => self.has_resized(client),
            Content::App(_) => false,
        };
        let Some(window) = self.window(id) else {
            return;
        };
        if placement == Placement::Fullscreen && window.placement != placement {
            window.previous = window.placement;
        }
        // It may never have drawn at a size of its own, or chosen another one since.
        let is_new = placement == Placement::Floating && window.wanted.is_none();
        let floats = window.placement == Placement::Floating && has_drawn;
        if window.mapped && (is_new || floats) {
            window.wanted = Some(window.floating.size() - vec2(0.0, bar));
        }
        window.placement = placement;
        window.dragged = Edges::default();
        self.configure(id);
        self.stale_layout = true;
    }

    /// Back from this placement to the one before.
    pub fn unplace(&mut self, id: WindowId, placement: Placement) {
        let Some(window) = self.window(id) else {
            return;
        };
        let to = match window.placement {
            now if now != placement => now,
            Placement::Fullscreen => window.previous,
            _ => Placement::Floating,
        };
        self.place(id, to);
    }

    /// Put it there, or back if it is there already.
    pub fn toggle(&mut self, id: WindowId, placement: Placement) {
        match self.window(id).map(|it| (it.placement, it.is_resizable())) {
            Some((now, _)) if now == placement => self.place(id, Placement::Floating),
            Some((_, true)) => self.place(id, placement),
            _ => {}
        }
    }

    pub fn start_move(&mut self, id: WindowId) {
        let from = self.seat.pointer;
        if self.seat.buttons.is_empty() {
            // It asks too late.
            return;
        }
        if let Some(window) = self.find(id) {
            self.grab = Some(Grab::Move {
                window: id,
                hold: from - window.frame_rect(self).min,
                from,
                snap: None,
            });
        }
    }

    pub fn start_resize(&mut self, id: WindowId, edges: Edges) {
        let from = self.seat.pointer;
        let Some(window) = self.find(id) else { return };
        let frame = window.frame_rect(self);
        let held = !self.seat.buttons.is_empty();
        if window.placement != Placement::Floating || !window.is_resizable() || !held {
            return;
        }
        if let Some(window) = self.window(id) {
            window.dragged = edges;
        }
        self.grab = Some(Grab::Resize {
            window: id,
            edges,
            frame,
            from,
        });
        self.configure(id);
    }

    /// The pointer moved while it holds a window.
    pub fn drag(&mut self) {
        let at = self.seat.pointer;
        let area = self.work_area();
        self.stale_layout = true;
        match self.grab {
            Some(Grab::Move {
                window: id,
                mut hold,
                from,
                ..
            }) => {
                let Some(window) = self.find(id) else { return };
                if window.placement != Placement::Floating {
                    if (at - from).length() < PULL {
                        return;
                    }
                    // Keep the pointer on the title bar of what is now a smaller window.
                    let part = hold.x / window.frame_rect(self).width();
                    hold.x = window.floating.width() * part;
                    self.place(id, Placement::Floating);
                }
                let snap = self.snap(at);
                let screen = self.screen;
                let rest = at - hold + vec2(0.0, self.pan);
                if let Some(window) = self.window(id) {
                    let snap = snap.filter(|_| window.is_resizable());
                    let size = window.floating.size();
                    let corner = screen.snap(reachable(rest, size, area));
                    window.floating = Rect::from_min_size(corner, size);
                    window.home = None;
                    self.grab = Some(Grab::Move {
                        window: id,
                        hold,
                        from,
                        snap,
                    });
                }
            }
            Some(Grab::Resize {
                window: id,
                edges,
                frame,
                from,
            }) => {
                // Its title bar stays below the bar.
                let by = pos2(at.x, at.y.max(area.top())) - from;
                let Some(window) = self.find(id) else { return };
                let bar = vec2(0.0, window.title_bar(self));
                let mut size = frame.size() - bar;
                let part = |low: bool, high: bool| (high as i32 - low as i32) as f32;
                size += by * vec2(part(edges.left, edges.right), part(edges.top, edges.bottom));
                let size = window.limit(size, self).round();
                let is_app = matches!(window.content, Content::App(_));
                if let Some(window) = self.window(id) {
                    window.wanted = Some(size);
                    window.home = None;
                }
                if is_app {
                    self.fit(id, size);
                } else {
                    self.configure(id);
                }
            }
            None => {}
        }
    }

    /// The pointer let go.
    pub fn drop_grab(&mut self) {
        self.stale_layout = true;
        match self.grab.take() {
            Some(Grab::Move {
                window,
                snap: Some(placement),
                ..
            }) => self.place(window, placement),
            // It no longer resizes.
            Some(Grab::Resize { window, .. }) => self.configure(window),
            _ => {}
        }
    }

    /// The screen, the bar or the dock changed its size. Only the first moves windows that float.
    pub fn arrange(&mut self, resized: bool) {
        let area = self.work_area();
        let screen = self.screen;
        let bars = self.windows.iter().map(|it| (it.id, it.own_bar(self)));
        for (id, bar) in bars.collect::<Vec<_>>() {
            let Some(window) = self.window(id) else {
                continue;
            };
            if resized {
                let home = window.home.unwrap_or(window.floating);
                let mut size = home.size();
                if window.is_resizable() {
                    size = size.min(area.size()).round();
                }
                if size != window.floating.size() {
                    window.wanted = Some(size - vec2(0.0, bar));
                }
                let last = (area.max - size).max(area.min);
                let corner = screen.snap(home.min.min(last).max(area.min));
                window.floating = Rect::from_min_size(corner, size);
                window.home = Some(home).filter(|it| *it != window.floating);
            }
            self.configure(id);
        }
        self.stale_layout = true;
    }

    /// The windows that can be seen, bottom to top. One that fills the screen hides the others.
    pub fn shown_windows(&self) -> impl DoubleEndedIterator<Item = &Window> {
        let fills = |it: &Window| it.is_shown() && it.placement.fills_screen();
        let first = self.windows.iter().rposition(fills).unwrap_or(0);
        self.windows[first..].iter().filter(|it| it.is_shown())
    }

    /// Whether a finger there holds the window at once instead of scrolling: on the title bar or
    /// around the edges that an app draws itself.
    pub fn is_handle(&self, id: WindowId, surface: &WlSurface, at: Pos2) -> bool {
        let Some(window) = self.find(id) else {
            return false;
        };
        let Content::Client(client) = &window.content else {
            return false;
        };
        let below = window.content_rect(self);
        let below = below.with_min_y(below.top() + FOREIGN_BAR * window.shrink(self));
        !window.decorated(self)
            && window.placement != Placement::Fullscreen
            && self.root(surface) == client.surface
            && !below.contains(at)
    }

    /// `reach`: how far outside of a window its edge can be grabbed.
    pub fn target_at(&self, at: Pos2, reach: f32) -> Target {
        for window in self.shown_windows().rev() {
            if let Content::Client(client) = &window.content {
                let popups = self.popups_of(window.id).rev().map(|(popup, _)| popup);
                let mut roots = popups.chain([&client.surface]);
                if let Some((surface, to_screen)) = roots.find_map(|it| self.surface_at(it, at)) {
                    return Target::Client(window.id, surface, to_screen);
                }
            }
            let mut frame = window.frame_rect(self);
            let floats = window.placement == Placement::Floating && window.is_resizable();
            if floats && window.outlined(self) {
                frame = frame.expand(reach);
            }
            if frame.contains(at) {
                return Target::Frame(window.id);
            }
        }
        Target::Nothing
    }
}

/// The closest place to `corner` where the title bar can still be grabbed.
fn reachable(corner: Pos2, size: Vec2, area: Rect) -> Pos2 {
    let seen = IN_SIGHT.min(size.x);
    let (left, right) = (area.left() + seen - size.x, area.right() - seen);
    let (top, bottom) = (area.top(), area.bottom() - TITLE_BAR);
    pos2(corner.x.max(left).min(right), corner.y.min(bottom).max(top))
}

impl Grab {
    pub fn window(&self) -> WindowId {
        match self {
            Self::Move { window, .. } | Self::Resize { window, .. } => *window,
        }
    }
}
