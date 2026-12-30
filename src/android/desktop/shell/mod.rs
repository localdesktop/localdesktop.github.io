//! Everything on the desktop that we draw: windows, the bar, the dock, menus and our own apps.

pub mod agents;
pub mod bar;
mod calendar;
pub mod clipboard;
mod dock;
mod drag;
pub mod file_icons;
pub mod frame;
mod ground;
pub mod icons;
pub mod in_use;
pub mod launcher;
pub mod layout;
mod markdown;
mod notices;
pub mod pan;
pub mod phone;
mod quit;
mod results;
pub mod screenshot;
mod share;
pub mod shortcuts;
mod spaces;
mod split;
mod status;
mod switcher;
pub mod theme;
mod tray;
pub mod widgets;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use android_activity::AndroidApp;
use egui::{
    epaint::{ClippedShape, MarginF32, Primitive},
    vec2, Align2, Area, ClippedPrimitive, Color32, Context, CursorIcon, Event, IMEPurpose, Id,
    LayerId, Order, PlatformOutput, Popup, Pos2, RawInput, Rect, SafeAreaInsets, Sense,
    TextureHandle, Theme, Vec2, ViewportId, ViewportInfo,
};

use self::{
    bar::Bar, clipboard::Panel, dock::Dock, drag::Arrival, frame::Looks, launcher::Launcher,
    notices::Notices, pan::Pan, quit::List, screenshot::Camera, share::Picker,
    shortcuts::Shortcuts, spaces::Slides, switcher::Switcher,
};
use super::{
    agents::Agents,
    android_apps,
    apps::{
        files::{self, Browser},
        settings::Page,
        OurApp,
    },
    dbus::portal::Ask,
    entries::{self, Entries},
    history::History,
    language::Language,
    places::Open,
    render::Renderer,
    server::{Dragged, Icon, Screen, Selection, Server, PHONE},
    session,
    settings::Settings,
    system,
    windows::{Content, Grab, Placement, WindowId},
};
use crate::android::{
    bridges::{self, Bridge, Door},
    external_display,
};

/// What the parts of the shell and our apps ask for. It happens once everything is drawn.
#[derive(Clone)]
pub enum Action {
    Raise(WindowId),
    Close(WindowId),
    Minimize(WindowId),
    /// Or back, if it is there already.
    Place(WindowId, Placement),
    Move(WindowId),
    /// To this screen and virtual desktop.
    MoveTo(WindowId, (i32, usize)),
    /// The same without a window.
    GoTo((i32, usize)),
    /// Give up a virtual desktop.
    CloseSpace((i32, usize)),
    Resize(WindowId, super::windows::Edges),
    /// Put what this window shares with those next to it back to the middle.
    Center(WindowId, super::windows::Edges),
    /// The pointer holds files that look like this.
    Drag(Vec<PathBuf>, TextureHandle),
    /// Start one of our apps.
    Open(OurApp),
    /// Run a command in Linux.
    Run(String),
    /// The same for an app, which the dock shows until it has a window.
    Start {
        app: String,
        command: String,
    },
    /// Start an app of Android, by the name of its activity.
    StartInAndroid(String),
    /// Do this once Android lets us: see `bridges::connect`.
    Connect(Bridge, Option<Box<Action>>),
    /// Show this page of Android's settings.
    Door(&'static Door),
    /// Show this page of our settings.
    ShowSettings(Page),
    /// Keep the app with this id in the dock, or not anymore.
    Pin(String),
    /// Press keys such as "Ctrl+C" in the window with the focus.
    Press(String),
    /// Put this on the clipboard, unless it is there already, and into the window with the focus.
    Paste(Option<Selection>),
    /// Put this on the clipboard, or empty it.
    Copy(Option<Selection>),
    /// End everything, and start again with the same windows.
    Restart,
    /// End everything. The next start is with an empty desktop.
    Quit,
    Screenshot(screenshot::Subject),
    /// End the app with this id at once.
    ForceQuit(String),
    /// It ended by itself, with this code.
    Stopped(String, i64),
    /// Have the files of a folder on the desktop, by its path from the user's home, or none.
    ShowOnDesktop(Option<String>),
    /// Put the app with this id there, or take it away.
    ToggleIcon(String),
    /// Watch the screen of this agent.
    ShowAgent(u32),
    Do(fn(&mut Shell, &mut Server)),
    /// An app wants something of the screen, or no longer does. Dropping it answers, so copies of
    /// the action share it.
    Ask(Arc<Ask>),
    Withdrawn(String),
    /// Nobody in a call sees the screen anymore.
    StopSharing,
}

/// What the parts of the shell and our apps have in common.
pub struct Shared {
    pub android_app: AndroidApp,
    pub entries: Entries,
    /// Saved when they change.
    pub settings: Settings,
    pub actions: Vec<Action>,
    /// What an app can take if it is over its window: see `Chrome`.
    pub drag: Option<Dragged>,
    pub screens: Vec<Screen>,
    /// What can be pasted now, and what was copied before.
    pub copied: Option<Selection>,
    pub history: History,
    /// The settings wait for keys, which do nothing else meanwhile.
    pub records: bool,
    /// Those that were pressed: see `Keyboard::shortcut`.
    pub recorded: Option<String>,
    /// The windows of apps that don't answer.
    pub hanging: Vec<WindowId>,
    /// What Settings has to show.
    pub settings_page: Option<Page>,
    /// The id of an app that the settings ask about, to remove it from Linux.
    pub removes: Option<String>,
    pub agents: Agents,
}

/// Of the apps it opens again: Android ends us if we have more than 32 processes.
const MOST: usize = 8;
/// How to have more processes than Android allows at first. In Android's browser, as one in Linux
/// takes half of them.
const HELP: Action = Action::Do(|shell, _| {
    let link = "https://localdesktop.github.io/docs/user/getting-started#read-this-if-you-use-android-12-or-newer";
    system::open_link(&shell.shared.android_app, link);
});

pub struct Shell {
    pub ctx: Context,
    pub shared: Shared,
    /// The id of the screen that egui keeps its menus on.
    menus_on: i32,
    /// The user chose another size for a screen, or another place.
    pub resizes: bool,
    /// The window that had the keys in the last pass.
    focus: Option<WindowId>,
    /// What Linux apps were told last.
    look: Option<(bool, (&'static str, Color32), bool)>,
    looks: Looks,
    slides: Slides,
    bar: Bar,
    dock: Dock,
    launcher: Launcher,
    switcher: Switcher,
    pub notices: Notices,
    shortcuts: Shortcuts,
    arrivals: Vec<Arrival>,
    clipboard: Option<Panel>,
    camera: Camera,
    list: Option<List>,
    pub picker: Option<Picker>,
    /// When the user ended an app.
    ended: Option<Instant>,
    /// The files on the desktop, if the user wants to see any.
    icons: Option<Browser>,
    /// For the next pass.
    pub events: Vec<Event>,
    /// See `Action::Press`.
    pub presses: Vec<String>,
    /// What was drawn last on each of the screens, relative to its corner.
    pub shapes: Vec<Vec<ClippedPrimitive>>,
    /// The windows of ours that there shall be pictures of, relative to their corners.
    pub pictures: HashMap<WindowId, Vec<ClippedShape>>,
    pub output: PlatformOutput,
    /// How many points of the screen's bottom Android's keyboard covers right now.
    pub keyboard: f32,
    pan: Pan,
    /// The pointer follows a mouse, not a finger, so it can be seen.
    has_mouse: bool,
    repaint_at: Option<Instant>,
    /// Another thread has something new to show.
    asked: Arc<AtomicBool>,
    /// Someone wrote the file of the settings.
    rewritten: Arc<AtomicBool>,
    start: Instant,
}

impl Shell {
    /// `wake` ends the sleep of the main loop.
    pub fn new(
        android_app: AndroidApp,
        settings: Settings,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let ctx = Context::default();
        theme::install(&ctx);
        system::start(android_app.clone(), ctx.clone());
        let asked = Arc::new(AtomicBool::new(false));
        let ask = asked.clone();
        ctx.set_request_repaint_callback(move |request| {
            if request.delay.is_zero() {
                ask.store(true, Ordering::Relaxed);
                wake();
            }
        });
        let rewritten = Arc::new(AtomicBool::new(false));
        let (rewrite, repaint) = (rewritten.clone(), ctx.clone());
        Settings::watch(move || {
            rewrite.store(true, Ordering::Relaxed);
            repaint.request_repaint();
        });
        let notices = Notices::new(&ctx);
        let language = Language::of(&android_app, settings.english_apps);
        Self {
            ctx,
            shared: Shared {
                android_app,
                entries: Entries::load(language),
                settings,
                actions: Vec::new(),
                drag: None,
                screens: Vec::new(),
                copied: None,
                history: History::load(),
                records: false,
                recorded: None,
                hanging: Vec::new(),
                settings_page: None,
                removes: None,
                agents: Agents::default(),
            },
            menus_on: PHONE,
            resizes: false,
            focus: None,
            look: None,
            looks: Looks::default(),
            slides: Slides::default(),
            bar: Bar::default(),
            dock: Dock::default(),
            launcher: Launcher::new(),
            switcher: Switcher::default(),
            notices,
            shortcuts: Shortcuts::default(),
            arrivals: Vec::new(),
            clipboard: None,
            camera: Camera::default(),
            list: None,
            picker: None,
            ended: None,
            icons: None,
            events: Vec::new(),
            presses: Vec::new(),
            shapes: Vec::new(),
            pictures: HashMap::new(),
            output: PlatformOutput::default(),
            keyboard: 0.0,
            pan: Pan::default(),
            has_mouse: false,
            repaint_at: Some(Instant::now()),
            asked,
            rewritten,
            start: Instant::now(),
        }
    }

    /// When it wants to be drawn again, if nothing else happens.
    pub fn repaint_at(&self) -> Option<Instant> {
        if self.events.is_empty() && !self.asked.load(Ordering::Relaxed) {
            self.repaint_at
        } else {
            Some(Instant::now())
        }
    }

    /// Our app that has the keys is a terminal, where Ctrl+C and such mean something else.
    pub fn in_terminal(&self) -> bool {
        let ime = self.output.ime;
        ime.is_some_and(|it| it.purpose == IMEPurpose::Terminal)
    }

    pub fn repaint(&mut self) {
        self.repaint_at = Some(Instant::now());
    }

    /// Menus, the dock and such are above the windows, and get what the pointer does there.
    pub fn covers(&self, at: Pos2) -> bool {
        let layer = self.ctx.layer_id_at(at);
        layer.is_some_and(|layer| layer.order > Order::Middle)
    }

    /// Behind the windows there are files.
    pub fn has_icons(&self) -> bool {
        self.icons.is_some()
    }

    /// Windows that are otherwise covered or minimized are on the screen.
    pub fn shows_all_windows(&self) -> bool {
        self.switcher.part > 0.0 || self.picker.is_some()
    }

    /// The keys are for us, not for a Linux app.
    pub fn takes_keys(&self, server: &Server) -> bool {
        let window = server.focused_window();
        let ours = window.is_none_or(|it| matches!(it.content, Content::App(_)));
        ours || self.is_open()
    }

    /// Something of the shell that needs the keys, or a menu.
    pub fn is_open(&self) -> bool {
        self.covers_windows() || egui::Popup::is_any_open(&self.ctx)
    }

    /// Something that is above the windows, and needs the keys itself.
    fn covers_windows(&self) -> bool {
        self.launcher.open || self.switcher.takes_keys() || self.camera.is_choosing()
    }

    pub fn draw(&mut self, server: &mut Server, renderer: &mut Renderer) {
        let look = (
            self.shared.settings.is_dark(),
            self.shared.settings.accent(),
            self.shared.settings.mac_buttons,
        );
        if self.look.replace(look) != Some(look) {
            self.ctx.set_theme(Theme::from_dark_mode(look.0));
            theme::set_accent(&self.ctx, look.1 .1);
            if !server.is_guest {
                let palette = theme::palette(&self.ctx.global_style().visuals);
                self.shared.settings.apply_theme(palette);
            }
        }
        let mut events = std::mem::take(&mut self.events);
        let is_touch = |it: &Event| matches!(it, Event::Touch { .. });
        let touch = events.iter().position(is_touch);
        // A finger would hit the bar without seeing it, and the page would jump. Below zero, it is only
        // drawn.
        let bar = if widgets::is_mouse(&self.ctx) && touch.is_none() {
            theme::SCROLL_BAR
        } else {
            -1.0
        };
        if self.ctx.global_style().spacing.scroll.bar_width != bar {
            self.ctx
                .global_style_mut(|it| it.spacing.scroll.bar_width = bar);
            if let Some(index) = touch {
                // What it presses is from the pass before, so that waits for one without the mouse.
                self.events = events.split_off(index + 1);
            }
        }
        if std::mem::replace(&mut self.focus, server.focus) != server.focus {
            // Or a text field or terminal in the window before would keep the keys.
            self.ctx.memory_mut(|it| it.stop_text_input());
        }
        server.follow(&self.shared.settings);
        let before = self.shared.settings.clone();
        if self.rewritten.swap(false, Ordering::Relaxed) {
            self.shared.settings.reload();
        }
        server.covered = self.covered();
        if !egui::Popup::is_any_open(&self.ctx) {
            self.menus_on = server.pointer_screen().id;
        }
        let rects = server.screens.iter().map(|it| it.rect());
        let all = rects.fold(Rect::NOTHING, Rect::union);
        let menus = server.screen(self.menus_on).rect();
        let around = MarginF32 {
            left: menus.left() - all.left(),
            right: all.right() - menus.right(),
            top: menus.top() - all.top(),
            bottom: all.bottom() - menus.bottom() + server.covered,
        };
        let input = RawInput {
            screen_rect: Some(all),
            // Menus keep out of it.
            safe_area_insets: Some(SafeAreaInsets(around)),
            max_texture_side: Some(renderer.max_texture()),
            time: Some(self.start.elapsed().as_secs_f64()),
            focused: self.takes_keys(server),
            events,
            viewports: [(
                ViewportId::ROOT,
                ViewportInfo {
                    native_pixels_per_point: Some(server.scale()),
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        server.stale_layout = false;
        server.changed_at = Instant::now();
        self.asked.store(false, Ordering::Relaxed);
        let ctx = self.ctx.clone();
        let mut output = ctx.run_pass(input, |ctx| self.pass(ctx, server));
        let shapes = ctx.tessellate(output.shapes, output.pixels_per_point);
        self.shapes = divide(shapes, &server.screens);
        for screen in &mut server.screens {
            screen.is_stale = true;
        }
        renderer.update_textures(&mut output.textures_delta);
        renderer.free_textures(output.textures_delta.free.drain());
        // Those that still fade out need theirs.
        if server.closed.is_empty() {
            renderer.free_textures(server.dropped_pictures.drain(..));
        }
        let ime = std::mem::replace(&mut self.output, output.platform_output).ime;
        let viewport = &output.viewport_output[&ViewportId::ROOT];
        let delay = viewport.repaint_delay;
        self.repaint_at = (delay < Duration::from_secs(3600)).then(|| Instant::now() + delay);
        if server.covered > 0.0 && self.output.ime != ime {
            // The windows may have to move for it.
            self.repaint();
        }
        if self.shared.settings != before {
            let settings = &self.shared.settings;
            settings.save();
            let sizes = |it: &Settings| (it.extra_scale, it.displays.clone());
            self.resizes |= sizes(settings) != sizes(&before);
            if settings.android_apps != before.android_apps {
                android_apps::refresh(&self.shared);
            }
            if settings.english_apps != before.english_apps {
                self.speak();
            }
            self.repaint();
        }
    }

    fn pass(&mut self, ctx: &Context, server: &mut Server) {
        self.pan(ctx, server);
        self.slides.follow(ctx, server);
        if server.is_guest {
            ground::show(ctx, server);
            self.windows(ctx, server);
            self.drag(ctx, server);
            if server.focus.is_some() && !self.has_mouse && server.covered == 0.0 {
                self.keyboard_button(ctx, server);
            }
            return self.order(ctx, server);
        }
        if self.measure(server) {
            server.arrange(&[]);
        }
        self.shared.screens = server.screens.clone();
        server.forget_splits();
        ground::show(ctx, server);
        self.switcher.arrange(ctx, server, &self.slides);
        self.shared.drag = server.dragged(ctx);
        self.shared.copied = server.data.selection.clone();
        self.shared.records = false;
        // On top of everything, so it takes its keys first.
        self.screenshots(ctx, server);
        self.icons(ctx, server);
        self.windows(ctx, server);
        self.splits(ctx, server);
        self.switcher.show(ctx, server, &mut self.shared);
        self.docks(ctx, server);
        self.shared.agents.menu_open = false;
        self.bars(ctx, server);
        let shared = &mut self.shared;
        self.switcher.open &= !self.launcher.open;
        self.launcher.show(ctx, server, shared);
        self.notices.show(ctx, server, shared);
        self.hanging(ctx, server);
        self.show_clipboard(ctx, server);
        self.show_list(ctx, server);
        self.show_picker(ctx, server);
        self.agents(ctx, server);
        self.drag(ctx, server);
        self.order(ctx, server);
        for window in &server.windows {
            if matches!(&window.content, Content::App(app) if app.borrow().is_done()) {
                self.shared.actions.push(Action::Close(window.id));
            }
        }
        if session::has_started() {
            self.reopen(server);
            if session::was_killed() {
                let title = format!(
                    "Android ended your apps: it only allows {} processes",
                    session::LIMIT
                );
                self.notices.tell(ctx, title, vec![("Help", HELP)]);
            }
        }
        for action in std::mem::take(&mut self.shared.actions) {
            self.act(action, server);
        }
        if let Some(at) = server.keeps_at {
            match at.checked_duration_since(Instant::now()) {
                Some(rest) => ctx.request_repaint_after(rest),
                None => self.keep_open(server, false),
            }
        }
        if let Some(grab) = &server.grab {
            ctx.set_cursor_icon(match grab {
                Grab::Move { .. } => CursorIcon::Grabbing,
                Grab::Resize { edges, .. } | Grab::Split { edges, .. } => frame::cursor(*edges),
            });
        }
    }

    /// Use the language of Android, or the one the user chose.
    pub fn speak(&mut self) {
        let shared = &mut self.shared;
        let language = Language::of(&shared.android_app, shared.settings.english_apps);
        if language != shared.entries.language {
            session::speak(language.clone());
            shared.entries = Entries::load(language);
        }
    }

    /// The apps with windows.
    fn open_apps(&self, server: &Server) -> Vec<Open> {
        let mut open = Vec::new();
        for window in server.main_windows() {
            let (app, Some(_)) = self.shared.entries.app_of(window) else {
                continue;
            };
            let (is_ours, folder) = match &window.content {
                Content::App(app) => (true, app.borrow().folder()),
                Content::Client(_) => (false, None),
            };
            let app = Open { app, folder };
            // Other apps know their windows themselves.
            if is_ours || !open.contains(&app) {
                open.push(app);
            }
        }
        open
    }

    /// Remember what is open and where, for when Android ends us. `leaves`: it may from now on.
    pub fn keep_open(&self, server: &mut Server, leaves: bool) {
        server.keep_places();
        if !server.is_guest {
            let open = self.open_apps(server);
            server.keeps_at = server.places.keep_open(open, leaves);
        }
    }

    /// Open what was open when Android ended us, or only Linux.
    fn reopen(&mut self, server: &mut Server) {
        let open = self.open_apps(server);
        let gone = server.places.reopen(&open);
        let too_many = gone.len().saturating_sub(MOST);
        let autostart = entries::autostart();
        let Shared {
            entries, actions, ..
        } = &mut self.shared;
        for Open { app, folder } in &gone[too_many..] {
            if autostart.iter().all(|it| it.id != *app) {
                actions.extend(entries.get(app).map(|it| it.start(folder.as_deref())));
            }
        }
        self.keep_open(server, false);
    }

    /// Returns whether the bar and the dock now leave more or less room for the windows.
    pub fn measure(&self, server: &mut Server) -> bool {
        if server.is_guest {
            return false;
        }
        let mut changed = false;
        for index in 0..server.screens.len() {
            let screen = &server.screens[index];
            let position = dock::position(screen, &self.shared.settings);
            let full = server.is_fullscreen(screen.id);
            let sizes = match full {
                true => (0.0, 0.0, position),
                false => (bar::HEIGHT, dock::size(screen, &self.shared), position),
            };
            changed |= (screen.panel, screen.dock, screen.dock_side) != sizes;
            let screen = &mut server.screens[index];
            (screen.panel, screen.dock, screen.dock_side) = sizes;
        }
        changed
    }

    pub fn has_mouse(&self) -> bool {
        self.has_mouse
    }

    pub fn set_has_mouse(&mut self, has_mouse: bool) {
        if std::mem::replace(&mut self.has_mouse, has_mouse) != has_mouse {
            self.repaint();
        }
    }

    /// Another desktop doesn't tell when a finger is on a text field. The button can be dragged,
    /// and has a place for each way to hold the screen.
    fn keyboard_button(&self, ctx: &Context, server: &Server) {
        let screen = server.screens[0].rect();
        let at = screen.right_center() - vec2(theme::GAP, 0.0);
        let id = Id::unique(format!("keyboard {screen}"));
        let area = Area::new(id).order(Order::Foreground);
        area.pivot(Align2::RIGHT_CENTER)
            .default_pos(at)
            .show(ctx, |ui| {
                let palette = theme::palette(ui.visuals());
                let (rect, button) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::CLICK);
                ui.painter()
                    .circle_filled(rect.center(), 22.0, palette.chosen);
                icons::paint(ui, "keyboard", rect.center(), 22.0, palette.on_chosen);
                if button.clicked() {
                    external_display::show_keyboard(&self.shared.android_app);
                }
            });
    }

    fn act(&mut self, action: Action, server: &mut Server) {
        let has_turn = self.shared.agents.turn.is_some();
        match action {
            // An agent clicked on it.
            Action::Restart | Action::Quit | Action::ForceQuit(_) if has_turn => {}
            // The dock leads out of the overview.
            Action::Raise(id) | Action::Minimize(id) if std::mem::take(&mut self.switcher.open) => {
                server.raise(id)
            }
            Action::Raise(id) => server.raise(id),
            Action::Close(id) => server.close(id),
            Action::Minimize(id) => server.minimize(id),
            Action::Place(id, placement) => server.toggle(id, placement),
            Action::Move(id) => server.start_move(id),
            Action::MoveTo(id, to) => server.move_to(id, to),
            Action::GoTo(desktop) => server.show_space(desktop),
            Action::CloseSpace(desktop) => server.close_space(desktop),
            Action::Resize(id, edges) => server.start_resize(id, edges),
            Action::Center(id, edges) => server.set_split(id, edges, Vec2::splat(0.5)),
            Action::Drag(files, picture) => {
                let icon = Icon::Files(picture, files.len());
                server.start_drag(Some(files[..].into()), None, Some(icon));
            }
            Action::Open(app) => {
                let id = app.id();
                let same = server.windows.iter().find(|it| it.app_id == id);
                match same.map(|it| it.id) {
                    Some(window) if matches!(app, OurApp::Settings) => server.raise(window),
                    _ => {
                        if let Some(app) = app.start(&self.ctx) {
                            server.open_app(id, app);
                        }
                    }
                }
            }
            Action::Run(command) => session::run(&command),
            Action::Start { app, command } => {
                let now = self.ctx.input(|it| it.time);
                session::start_app(&app, &command);
                self.dock.starts(app, now, server.last_window);
            }
            Action::StartInAndroid(activity) => {
                android_apps::start(&self.shared.android_app, &activity);
            }
            Action::Connect(bridge, then) => {
                bridges::connect(&self.shared.android_app, bridge, then.map(|it| *it));
            }
            Action::Door(door) => bridges::open(&self.shared.android_app, door),
            Action::ShowSettings(page) => {
                self.shared.settings_page = Some(page);
                self.act(Action::Open(OurApp::Settings), server);
            }
            Action::Pin(id) => {
                let pinned = &mut self.shared.settings.pinned;
                match pinned.iter().position(|it| *it == id) {
                    Some(at) => _ = pinned.remove(at),
                    None => pinned.push(id),
                }
            }
            Action::Press(keys) => self.presses.push(keys),
            Action::Paste(what) => {
                if what.is_some() {
                    server.select(what);
                }
                let in_terminal = server.focused_window().is_some_and(|it| {
                    let entry = self.shared.entries.of_window(&it.app_id);
                    it.app_id == "terminal" || entry.is_some_and(|it| it.is_terminal)
                });
                let keys = match in_terminal {
                    true => "Ctrl+Shift+V",
                    false => "Ctrl+V",
                };
                self.presses.push(keys.into());
            }
            Action::Copy(what) => server.select(what),
            Action::Restart => {
                self.keep_open(server, true);
                system::restart(&self.shared.android_app);
            }
            Action::Quit => {
                server.places.quits = true;
                system::quit(&self.shared.android_app);
            }
            Action::Screenshot(subject) => {
                Popup::close_all(&self.ctx);
                self.camera.ask(subject);
            }
            Action::ForceQuit(app) => self.force_quit(app, server),
            Action::Stopped(app, code) => self.stopped(&app, code),
            Action::ShowOnDesktop(folder) => {
                files::show_on_desktop(folder, &mut self.shared.settings);
                self.icons = None;
            }
            Action::ToggleIcon(id) => {
                let app = self.shared.entries.get(&id);
                if let Some((icons, app)) = self.icons.as_mut().zip(app) {
                    icons.toggle_app(app);
                }
            }
            Action::ShowAgent(id) => self.show_agent(id, server),
            Action::Do(what) => what(self, server),
            Action::Ask(ask) => match Arc::into_inner(ask) {
                Some(ask) if ask.what() == "Start" => self.pick(ask, server),
                Some(ask) => {
                    Popup::close_all(&self.ctx);
                    self.camera.answer(ask);
                }
                None => (),
            },
            Action::Withdrawn(path) => {
                self.picker.take_if(|it| it.ask.has_path(&path));
                self.camera.withdraw(&path);
            }
            Action::StopSharing => server.stop_sharing(),
        }
        server.stale_layout = true;
    }

    /// Keep the layers in the order of the windows. Only one can be raised per pass.
    fn order(&self, ctx: &Context, server: &Server) {
        let pushed = |id| self.switcher.pushed(server, id).is_some();
        let mut wanted: Vec<_> = server.shown_windows().map(|it| it.id).collect();
        wanted.sort_by_key(|it| pushed(*it));
        let wanted: Vec<_> = wanted.into_iter().map(layer).collect();
        let layers: Vec<_> = ctx.memory(|memory| {
            let ours = memory.layer_ids().filter(|it| wanted.contains(it));
            ours.collect()
        });
        // Those that already follow each other stay. The first one that doesn't goes to the top,
        // and the next pass raises the one after it.
        let mut wanted = wanted.into_iter().peekable();
        for layer in layers {
            wanted.next_if_eq(&layer);
        }
        if let Some(next) = wanted.next() {
            ctx.move_to_top(next);
            ctx.request_repaint();
        }
    }
}

/// What is on each of the screens, relative to its corner.
fn divide(shapes: Vec<ClippedPrimitive>, screens: &[Screen]) -> Vec<Vec<ClippedPrimitive>> {
    if screens.len() == 1 {
        return vec![shapes];
    }
    let on = |screen: &Screen| {
        let (rect, by) = (screen.rect(), -screen.origin.to_vec2());
        let parts = shapes.iter().filter_map(|shape| {
            let Primitive::Mesh(mesh) = &shape.primitive else {
                return None;
            };
            let is_there = shape.clip_rect.intersects(rect) && mesh.calc_bounds().intersects(rect);
            let mut mesh = is_there.then(|| mesh.clone())?;
            mesh.translate(by);
            Some(ClippedPrimitive {
                clip_rect: shape.clip_rect.intersect(rect).translate(by),
                primitive: Primitive::Mesh(mesh),
            })
        });
        parts.collect()
    };
    screens.iter().map(on).collect()
}

fn layer(window: WindowId) -> LayerId {
    LayerId::new(Order::Middle, Id::unique(("window", window)))
}
