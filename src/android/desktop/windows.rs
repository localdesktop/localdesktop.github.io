//! Opens, places, moves and closes windows, those of Linux apps and our own alike.

use std::{cell::RefCell, rc::Rc, time::Instant};

use egui::{emath::TSTransform, pos2, vec2, Pos2, Rect, Vec2};
use serde::{Deserialize, Serialize};
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::Resource;

use super::{
    apps::App,
    places::{Place, SETTLED},
    server::{is_x11, Screen, Server, Toplevel},
};

/// They start at 1.
pub type WindowId = u64;
/// In place of a window: the files on the desktop.
pub const GROUND: WindowId = 0;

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

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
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

    /// It fills a part of the screen, next to others.
    pub fn is_part(self) -> bool {
        matches!(self, Self::Half { .. } | Self::Quarter { .. })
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
    /// The id of its screen, and which virtual desktop of that it is on.
    pub screen: i32,
    pub space: usize,
    pub placement: Placement,
    /// Before it went full screen.
    previous: Placement,
    /// Where it is on its screen while it floats, with its title bar.
    floating: Rect,
    /// Where it was before its screen went away or became too small for it.
    home: Option<Home>,
    /// The size of the content we asked a client for. Without one, it chooses.
    wanted: Option<Vec2>,
    pub min_size: Vec2,
    pub max_size: Vec2,
    /// The edges that were dragged last. The others stay in place when a client draws at another
    /// size.
    dragged: Edges,
}

#[derive(Clone, PartialEq)]
struct Home {
    /// Its name: a display gets another id each time it is connected.
    screen: String,
    space: usize,
    floating: Rect,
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
    /// The edges between windows that each fill a part of the screen, of which this is one.
    Split { window: WindowId, edges: Edges },
}

/// What is under the pointer.
pub enum Target {
    Client(WindowId, WlSurface, TSTransform),
    /// Something we draw: a title bar, the edge of a window or an app of ours.
    Frame(WindowId),
    /// The files on the desktop.
    Ground,
    Nothing,
}

impl Window {
    pub fn title(&self) -> String {
        match &self.content {
            Content::App(app) => app.borrow().title(),
            Content::Client(_) => self.title.clone(),
        }
    }

    /// Its screen goes away.
    pub fn leaves(&mut self, screen: &Screen) {
        self.home.get_or_insert(Home {
            screen: screen.name.clone(),
            space: self.space,
            floating: self.floating,
        });
    }

    /// Its screen and virtual desktop.
    pub fn desktop(&self) -> (i32, usize) {
        (self.screen, self.space)
    }

    pub fn is_open(&self) -> bool {
        self.mapped && !self.minimized
    }

    pub fn is_x11(&self) -> bool {
        matches!(&self.content, Content::Client(it) if is_x11(&it.surface))
    }

    /// Its virtual desktop is on the screen too.
    pub fn is_shown(&self, server: &Server) -> bool {
        self.is_open() && server.screen(self.screen).space == self.space
    }

    pub fn decorated(&self, server: &Server) -> bool {
        match &self.content {
            Content::App(_) => true,
            Content::Client(client) => {
                let surface = server.surfaces.get(&client.surface.id());
                !server.is_agents && surface.is_some_and(|surface| surface.decorated)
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
            Placement::Floating => {
                let origin = server.screen(self.screen).origin;
                self.floating.translate(origin.to_vec2())
            }
            placement => server.place_rect(self, placement),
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
        let room = server.place_rect(self, self.placement).size();
        let room = room - vec2(0.0, self.title_bar(server));
        let part = (room / self.min_size.max(vec2(1.0, 1.0))).min_elem();
        if part >= 1.0 || matches!(self.content, Content::App(_)) {
            return 1.0;
        }
        // Clients can be told a scale in these steps, and then draw sharply at it.
        let steps = server.screen(self.screen).scale * 120.0;
        (part * steps).floor().max(1.0) / steps
    }

    /// The pixels of its screen for each point of a client. The X server would tell the scale of a
    /// smaller window to all X11 apps.
    pub fn scale(&self, server: &Server) -> f32 {
        let shrink = if self.is_x11() {
            1.0
        } else {
            self.shrink(server)
        };
        server.screen(self.screen).scale * shrink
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

    /// Where this window is with this placement.
    pub fn place_rect(&self, window: &Window, placement: Placement) -> Rect {
        let screen = self.screen(window.screen);
        let area = screen.work_area();
        let middle = area.min + (area.size() * self.split(window)).round();
        let half = |right: bool| {
            let (left, other) = area.split_left_right_at_x(middle.x);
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
            Placement::Fullscreen => screen.rect(),
            Placement::Half { right } => half(right),
            Placement::Quarter { right, bottom } => {
                let (top, other) = half(right).split_top_bottom_at_y(middle.y);
                if bottom {
                    other
                } else {
                    top
                }
            }
        }
    }

    /// The edges of a window that others can be next to.
    pub fn inner_edges(&self, window: &Window) -> Edges {
        if !window.placement.is_part() {
            return Edges::default();
        }
        let area = self.screen(window.screen).work_area();
        let rect = self.place_rect(window, window.placement);
        Edges {
            left: rect.left() > area.left(),
            top: rect.top() > area.top(),
            right: rect.right() < area.right(),
            bottom: rect.bottom() < area.bottom(),
        }
    }

    /// The windows that share the split of this one.
    fn beside(&self, window: &Window) -> Vec<WindowId> {
        let all = self.windows.iter().filter(|it| it.placement.is_part());
        let all = all.filter(|it| it.is_open() && it.desktop() == window.desktop());
        all.map(|it| it.id).collect()
    }

    /// Move the edges between this window and those next to it.
    pub fn set_split(&mut self, id: WindowId, edges: Edges, to: Vec2) {
        let Some(window) = self.find(id) else { return };
        let area = self.screen(window.screen).work_area().size();
        let mut split = self.split(window);
        let (mut least, mut most) = (Vec2::splat(0.2), Vec2::splat(0.8));
        let beside = self.beside(window);
        for window in beside.iter().filter_map(|it| self.find(*it)) {
            let needs = window.min_size + vec2(0.0, window.title_bar(self));
            let needs = (needs / area).clamp(Vec2::splat(0.2), Vec2::splat(0.5));
            let inner = self.inner_edges(window);
            if inner.right {
                least.x = least.x.max(needs.x);
            }
            if inner.left {
                most.x = most.x.min(1.0 - needs.x);
            }
            if inner.bottom {
                least.y = least.y.max(needs.y);
            }
            if inner.top {
                most.y = most.y.min(1.0 - needs.y);
            }
        }
        let to = to.clamp(least, most);
        if edges.left || edges.right {
            split.x = to.x;
        }
        if edges.top || edges.bottom {
            split.y = to.y;
        }
        self.splits.insert(window.desktop(), split);
        for id in beside {
            self.configure(id);
        }
        self.stale_layout = true;
    }

    /// Once no window is side by side with another, the next ones start in the middle.
    pub fn forget_splits(&mut self) {
        let windows = &self.windows;
        self.splits.retain(|desktop, _| {
            let mut there = windows.iter().filter(|it| it.desktop() == *desktop);
            there.any(|it| it.placement.is_part())
        });
    }

    /// See `Server::splits`.
    pub fn split(&self, window: &Window) -> Vec2 {
        let split = self.splits.get(&window.desktop());
        split.copied().unwrap_or(Vec2::splat(0.5))
    }

    /// Where letting go of a dragged window puts it.
    fn snap(&self, at: Pos2) -> Option<Placement> {
        let area = self.pointer_screen().work_area();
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

    /// The window with its dialogs, and the ones of those.
    fn family(&self, id: WindowId) -> Vec<WindowId> {
        let main = self.main_window(id);
        let all = self.windows.iter().map(|it| it.id);
        all.filter(|it| self.main_window(*it) == main).collect()
    }

    /// The topmost window on this screen.
    fn top_window(&self, screen: i32) -> Option<&Window> {
        let mut windows = self.windows.iter().rev();
        windows.find(|it| it.screen == screen && it.is_shown(self))
    }

    pub fn is_fullscreen(&self, screen: i32) -> bool {
        self.top_window(screen).is_some_and(|it| {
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

    /// The topmost one on this screen, or the one its dialog belongs to.
    pub fn front_window(&self, screen: i32) -> Option<&Window> {
        self.find(self.main_window(self.top_window(screen)?.id))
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

    /// What Android's keyboard leaves of a screen's work area.
    pub fn in_sight(&self, screen: &Screen) -> Rect {
        let mut area = screen.work_area();
        let bottom = screen.size().y - self.covered;
        area.max.y = area.bottom().min(bottom);
        // A phone on its side has no room to spare, so the bar slides away.
        area.min.y -= (320.0 - bottom).clamp(0.0, screen.panel);
        area
    }

    /// How far this has to move up to be in sight, if it did by `now` already. The upper end of
    /// what is too tall matters more.
    pub fn lift(&self, screen: &Screen, rect: Rect, now: f32) -> f32 {
        let area = self.in_sight(screen);
        let most = (rect.top() - area.top()).min(self.covered);
        let up = now.max(rect.bottom() - area.bottom()).min(most);
        up.max(screen.panel - area.top())
    }

    /// What this window or the pointer shows is no longer up to date.
    pub fn mark_stale(&mut self, window: Option<WindowId>) {
        let window = window.and_then(|it| self.find(it));
        let (id, rect) = match window {
            Some(window) => (window.screen, window.frame_rect(self)),
            None => (self.pointer_screen().id, Rect::NOTHING),
        };
        for screen in &mut self.screens {
            screen.is_stale |= screen.id == id || screen.rect().intersects(rect);
        }
    }

    /// The virtual desktops of a screen. Those without windows are none, except for the one it
    /// shows, so they aren't always in a row.
    pub fn spaces(&self, screen: &Screen) -> Vec<usize> {
        let windows = self.windows.iter();
        let windows = windows.filter(|it| it.mapped && it.screen == screen.id);
        let mut spaces: Vec<_> = windows.map(|it| it.space).collect();
        spaces.push(screen.space);
        spaces.sort_unstable();
        spaces.dedup();
        spaces
    }

    pub fn show_space(&mut self, (screen, space): (i32, usize)) {
        let shown = self.screens.iter_mut().find(|it| it.id == screen);
        let Some(shown) = shown.filter(|it| it.space != space) else {
            return;
        };
        shown.space = space;
        // What the pointer holds comes along.
        self.drag();
        let windows = self.windows.iter().filter(|it| it.screen == screen);
        for id in windows.map(|it| it.id).collect::<Vec<_>>() {
            self.configure(id);
        }
        // Even if that is nothing, while another screen shows windows.
        self.set_focus(self.top_window(screen).map(|it| it.id));
    }

    /// An empty one after all others, unless the last one is empty.
    pub fn new_space(&self, screen: &Screen) -> Option<usize> {
        let last = *self.spaces(screen).last()?;
        let mut windows = self.windows.iter().filter(|it| it.mapped);
        let has_windows = windows.any(|it| it.desktop() == (screen.id, last));
        has_windows.then_some(last + 1)
    }

    /// The virtual desktop that is this many to the right of the one a screen shows.
    pub fn next_space(&self, screen: &Screen, by: isize) -> Option<usize> {
        let mut spaces = self.spaces(screen);
        spaces.extend(self.new_space(screen));
        let now = spaces.iter().position(|it| *it == screen.space)?;
        spaces.get(now.checked_add_signed(by)?).copied()
    }

    /// Go there on the screen with the pointer.
    pub fn step_space(&mut self, by: isize) {
        let screen = self.pointer_screen();
        if let (id, Some(space)) = (screen.id, self.next_space(screen, by)) {
            self.show_space((id, space));
        }
    }

    /// Its windows go to the one before.
    pub fn close_space(&mut self, (screen, space): (i32, usize)) {
        let spaces = self.spaces(self.screen(screen));
        let after = spaces.iter().find(|it| **it > space);
        let Some(to) = spaces.iter().rfind(|it| **it < space).or(after) else {
            return;
        };
        let windows = self.windows.iter().filter(|it| self.is_main(it));
        let windows = windows.filter(|it| it.desktop() == (screen, space));
        for id in windows.map(|it| it.id).collect::<Vec<_>>() {
            self.move_to(id, (screen, *to));
        }
        if self.screen(screen).space == space {
            self.show_space((screen, *to));
        }
    }

    /// Bring a window and its dialogs to another screen or virtual desktop, in front of the others.
    pub fn move_to(&mut self, id: WindowId, (screen, space): (i32, usize)) {
        let name = self.screen(screen).name.clone();
        let family = self.family(id);
        for id in &family {
            let Some(window) = self.window(*id) else {
                continue;
            };
            (window.screen, window.space) = (screen, space);
            if let Some(home) = &mut window.home {
                (home.screen, home.space) = (name.clone(), space);
            }
            // The pointer decides where the one is that it holds.
            if self.grab.is_none_or(|it| it.window() != *id) {
                self.settle(*id);
            }
        }
        self.announce_all_screens();
        self.windows.sort_by_key(|it| family.contains(&it.id));
        let is_shown = self.find(id).is_some_and(|it| it.is_shown(self));
        for id in family {
            self.configure(id);
            if !is_shown {
                self.pass_focus(id);
            }
        }
        if is_shown {
            self.focus_top();
        }
    }

    pub fn new_window(&mut self, content: Content) -> WindowId {
        self.last_window += 1;
        let screen = self.pointer_screen();
        let (screen, space) = (screen.id, screen.space);
        self.windows.push(Window {
            id: self.last_window,
            content,
            title: String::new(),
            app_id: String::new(),
            parent: None,
            mapped: false,
            minimized: false,
            screen,
            space,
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

    /// Whether it is the window of its app whose place is remembered. What an app shows while it
    /// starts has a fixed size, and is none.
    fn is_first(&self, window: &Window) -> bool {
        let mut others = self.windows.iter().filter(|it| self.is_main(it));
        !self.is_guest
            && !self.is_agents
            && !window.app_id.is_empty()
            && window.is_resizable()
            && !others
                .any(|it| it.id < window.id && it.is_resizable() && it.app_id == window.app_id)
    }

    /// The next first window of its app opens where this one is.
    fn keep_place(&mut self, id: WindowId) {
        let first = self.find(id).filter(|it| self.is_main(it));
        let Some(window) = first.filter(|it| self.is_first(it)) else {
            return;
        };
        let (screen, floating) = match &window.home {
            Some(home) => (home.screen.clone(), home.floating),
            None => (self.screen(window.screen).name.clone(), window.floating),
        };
        let placement = match window.placement {
            Placement::Fullscreen => window.previous,
            placement => placement,
        };
        let place = Place::new(window, screen, floating, placement);
        self.places.keep(place);
    }

    pub fn keep_places(&mut self) {
        for id in self.windows.iter().map(|it| it.id).collect::<Vec<_>>() {
            self.keep_place(id);
        }
    }

    /// Where a window of this app was last, if it is the first one now and there still is room.
    fn last_place(&self, window: &Window) -> Option<(&Screen, &Place)> {
        let floats = window.placement == Placement::Floating && window.parent.is_none();
        let place = self.places.of(&window.app_id);
        let place = place.filter(|_| floats && self.is_first(window))?;
        let screen = self.screens.iter().find(|it| it.name == place.screen)?;
        let area = screen.work_area().translate(-screen.origin.to_vec2());
        let fits = !is_small(area) && area.contains_rect(place.floating());
        fits.then_some((screen, place))
    }

    /// Show a new window, whose content has this size.
    pub fn map(&mut self, id: WindowId, content: Vec2) {
        let Some(window) = self.find(id) else { return };
        let bar = vec2(0.0, window.title_bar(self));
        let size = content + bar;
        let parent = window.parent.and_then(|it| self.find(it));
        let place = self.places.of(&window.app_id);
        let place = place.filter(|it| it.minimized && self.places.is_reopening());
        let was_minimized = place.is_some() && parent.is_none() && self.is_first(window);
        let last = self.last_place(window);
        let screen = last.map(|(screen, _)| screen);
        let screen = screen.unwrap_or(self.screen(parent.unwrap_or(window).screen));
        let (screen, last) = (screen.clone(), last.map(|(_, place)| place.clone()));
        let space = parent.map_or(screen.space, |it| it.space);
        let area = screen.work_area();
        let others = self.windows.iter().filter(|it| it.is_shown(self));
        let others = others.filter(|it| it.screen == screen.id).count();
        let parent = parent.map(|it| it.rest_rect(self));
        let too_large = size.x > area.width() * 0.95 || size.y > area.height() * 0.95;
        let fills = window.placement == Placement::Floating
            && parent.is_none()
            && window.is_resizable()
            && (too_large || is_small(area) || self.is_agents);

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
        let corner = screen.snap(corner - screen.origin.to_vec2());
        let mut floating = Rect::from_min_size(corner, size);
        if let Some(window) = self.window(id) {
            window.mapped = true;
            window.home = None;
            (window.screen, window.space) = (screen.id, space);
            if let Some(last) = last {
                floating = last.floating();
                window.placement = last.placement;
            } else if fills {
                window.placement = Placement::Maximized;
            }
            window.floating = floating;
            if floating.size() != asked {
                window.wanted = Some(floating.size() - bar);
            }
        }
        self.raise(id);
        if was_minimized {
            self.minimize(id);
        }
        self.list(id);
        self.keeps_at = Some(Instant::now() + SETTLED);
    }

    /// The client took its content away.
    pub fn unmap(&mut self, id: WindowId) {
        self.keep_place(id);
        self.keeps_at = Some(Instant::now() + SETTLED);
        if let Some(window) = self.window(id) {
            window.mapped = false;
        }
        self.unlist(id);
        self.pass_focus(id);
    }

    pub fn remove(&mut self, id: WindowId) {
        self.keep_place(id);
        self.keeps_at = Some(Instant::now() + SETTLED);
        if let Some(index) = self.windows.iter().position(|it| it.id == id) {
            let window = self.windows.remove(index);
            if window.is_shown(self) {
                self.closed.push(window);
            }
        }
        self.unlist(id);
        self.pass_focus(id);
    }

    pub fn close(&mut self, id: WindowId) {
        match self.find(id).map(|it| &it.content) {
            Some(Content::Client(client)) => {
                client.close();
                self.ping(&client.surface.clone());
            }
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
        let Some(window) = self.find(id) else {
            return false;
        };
        let area = self.screen(window.screen).work_area().size();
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
        if let Some(window) = self.find(id) {
            self.show_space(window.desktop());
        }
        self.focus_top();
        // The others are no longer suspended either.
        for id in family {
            self.configure(id);
        }
    }

    pub fn focus_top(&mut self) {
        let top = self.windows.iter().rev().find(|it| it.is_shown(self));
        self.set_focus(top.map(|it| it.id));
    }

    pub fn set_focus(&mut self, id: Option<WindowId>) {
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
        let family = self.family(id);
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
        if window.placement.is_part() && held {
            let inner = self.inner_edges(window);
            let edges = Edges {
                left: edges.left && inner.left,
                top: edges.top && inner.top,
                right: edges.right && inner.right,
                bottom: edges.bottom && inner.bottom,
            };
            if edges != Edges::default() {
                self.grab = Some(Grab::Split { window: id, edges });
            }
            return;
        }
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
        let screen = self.pointer_screen().clone();
        let area = screen.work_area();
        self.stale_layout = true;
        match self.grab {
            Some(Grab::Move {
                window: id,
                mut hold,
                from,
                ..
            }) => {
                let Some(window) = self.find(id) else { return };
                let is_pulled = (at - from).length() >= PULL;
                if window.placement != Placement::Floating {
                    if !is_pulled {
                        return;
                    }
                    // Keep the pointer on the title bar of what is now a smaller window, or in it.
                    let part = hold.x / window.frame_rect(self).width();
                    hold.x = window.floating.width() * part;
                    hold.y = hold.y.min(window.floating.height() / 2.0);
                    self.place(id, Placement::Floating);
                }
                let there = (screen.id, screen.space);
                if self.find(id).is_some_and(|it| it.desktop() != there) {
                    self.move_to(id, there);
                }
                let snap = self.snap(at);
                let rest = at - hold + vec2(0.0, self.pan);
                if let Some(window) = self.window(id) {
                    let snap = snap.filter(|_| is_pulled && window.is_resizable());
                    let size = window.floating.size();
                    let corner = reachable(rest, size, area) - screen.origin.to_vec2();
                    let corner = screen.snap(corner);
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
            Some(Grab::Split { window: id, edges }) => {
                let Some(window) = self.find(id) else { return };
                let area = self.screen(window.screen).work_area();
                self.set_split(id, edges, (at - area.min) / area.size());
            }
            None => {}
        }
    }

    /// The pointer changes where a window is right now, or its size.
    pub fn is_held(&self, window: &Window) -> bool {
        match self.grab {
            Some(Grab::Split { window: id, .. }) => {
                let desktop = self.find(id).map(|it| it.desktop());
                window.placement.is_part() && desktop == Some(window.desktop())
            }
            Some(grab) => grab.window() == window.id,
            None => false,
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
            Some(Grab::Split { window, .. }) => {
                let beside = self.find(window).map(|it| self.beside(it));
                for id in beside.into_iter().flatten() {
                    self.configure(id);
                }
            }
            _ => {}
        }
    }

    /// The screens, their bars or docks changed. Only on those that are `resized` windows that
    /// float have to move.
    pub fn arrange(&mut self, resized: &[i32]) {
        for id in self.windows.iter().map(|it| it.id).collect::<Vec<_>>() {
            let moves = |it: &Window| it.home.is_some() || resized.contains(&it.screen);
            if self.find(id).is_some_and(moves) {
                self.settle(id);
            }
            self.configure(id);
        }
        self.announce_all_screens();
        self.stale_layout = true;
    }

    /// Find a place for a window that floats, as close to its home as its screen has room.
    fn settle(&mut self, id: WindowId) {
        let Some(window) = self.find(id) else { return };
        let bar = window.own_bar(self);
        let now = self.screen(window.screen);
        let home = window.home.clone().unwrap_or(Home {
            screen: now.name.clone(),
            space: window.space,
            floating: window.floating,
        });
        let there = self.screens.iter().find(|it| it.name == home.screen);
        let screen = there.unwrap_or(now);
        let space = match screen.id {
            id if id == window.screen => window.space,
            _ if there.is_some() => home.space,
            _ => screen.space,
        };
        let (screen, area) = (screen.clone(), screen.work_area());
        let area = area.translate(-screen.origin.to_vec2());
        let Some(window) = self.window(id) else {
            return;
        };
        let has_moved = (window.screen, window.space) != (screen.id, space);
        (window.screen, window.space) = (screen.id, space);
        let mut size = home.floating.size();
        if window.is_resizable() {
            size = size.min(area.size()).round();
        }
        if size != window.floating.size() {
            window.wanted = Some(size - vec2(0.0, bar));
        }
        let last = (area.max - size).max(area.min);
        let corner = screen.snap(home.floating.min.min(last).max(area.min));
        window.floating = Rect::from_min_size(corner, size);
        let is_home = home.screen == screen.name && home.floating == window.floating;
        window.home = Some(home).filter(|_| !is_home);
        if has_moved {
            self.show_space((screen.id, space));
        }
    }

    /// The windows that can be seen, bottom to top. One that fills a screen hides others on it.
    pub fn shown_windows(&self) -> impl DoubleEndedIterator<Item = &Window> {
        let shown = self.windows.iter().enumerate();
        let shown = shown.filter(|(_, it)| it.is_shown(self));
        shown.filter_map(|(index, window)| {
            let mut above = self.windows[index + 1..].iter();
            let hidden = above.any(|it| {
                it.screen == window.screen && it.placement.fills_screen() && it.is_shown(self)
            });
            (!hidden).then_some(window)
        })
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

/// On a phone there is no room for windows side by side.
fn is_small(area: Rect) -> bool {
    area.width() < NARROW || area.height() < 480.0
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
            Self::Move { window, .. }
            | Self::Resize { window, .. }
            | Self::Split { window, .. } => *window,
        }
    }
}
