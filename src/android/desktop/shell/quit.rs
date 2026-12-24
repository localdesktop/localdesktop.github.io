//! Ending apps that don't answer, and telling about those that ended by themselves.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use egui::{
    vec2, Align, Align2, Area, Context, Frame, Id, LayerId, Layout, Order, Popup,
    PopupCloseBehavior, RectAlign, ScrollArea, Sense, Ui,
};

use super::{phone::open, theme, widgets, Action, Shell};
use crate::android::desktop::{
    apps::{files::words, OurApp},
    pictures,
    processes::{end, measure, App},
    server::{Program, Server},
    session::log_of,
    windows::Content,
};

const WIDTH: f32 = 440.0;
/// How often the list looks again.
const PAUSE: Duration = Duration::from_secs(1);
/// We hear that an app stopped at most this long after the user ended it.
const NEWS: Duration = Duration::from_secs(5);
/// The signal that Android ends processes with. A shell adds 128 to it.
const KILLED: i64 = 128 + 9;
const ANDROID: &str = "https://localdesktop.github.io/docs/user/getting-started#read-this-if-you-use-android-12-or-newer";

/// The apps, as long as the list is open.
pub type List = Arc<Mutex<Vec<App>>>;

fn lock(list: &List) -> MutexGuard<'_, Vec<App>> {
    list.lock().unwrap_or_else(PoisonError::into_inner)
}

fn id() -> Id {
    Id::unique("force quit")
}

impl Shell {
    /// The Linux apps that have windows, with what they took at last.
    fn running(&self, server: &Server, last: &[App]) -> Vec<App> {
        let mut apps: Vec<App> = Vec::new();
        for window in server.main_windows() {
            let Content::Client(client) = &window.content else {
                continue;
            };
            let id = self.shared.entries.app_of(window).0;
            let index = apps.iter().position(|it| it.id == id);
            let index = index.unwrap_or_else(|| {
                let last = last.iter().find(|it| it.id == id).cloned();
                apps.push(App {
                    id,
                    roots: Vec::new(),
                    ..last.unwrap_or_default()
                });
                apps.len() - 1
            });
            apps[index].roots.extend(Program::of(&client.surface));
        }
        apps
    }

    pub(super) fn force_quit(&mut self, app: String, server: &Server) {
        let running = self.running(server, &[]);
        thread::spawn(move || end(&app, &running));
        self.ended = Some(Instant::now());
    }

    /// An app from the launcher or the dock ended with this code.
    pub(super) fn stopped(&mut self, app: &str, code: i64) {
        self.dock.stopped(app);
        if self.ended.is_some_and(|it| it.elapsed() < NEWS) {
            return;
        }
        let entry = self.shared.entries.get(app);
        let name = entry.map_or(app, |it| &it.name);
        let (title, action) = if code == KILLED {
            let title = format!("Android ended {name}");
            (title, ("Why", open(ANDROID)))
        } else {
            let show = OurApp::Terminal(Some(format!("less +G {}", log_of(app))));
            (format!("{name} stopped"), ("Details", Action::Open(show)))
        };
        self.notices.tell(&self.ctx, title, vec![action]);
    }

    /// On the windows of apps that don't answer.
    pub(super) fn hanging(&mut self, ctx: &Context, server: &mut Server) {
        self.shared.hanging.clear();
        let mut patient = Vec::new();
        for window in server.main_windows() {
            let Content::Client(client) = &window.content else {
                continue;
            };
            if !server.hangs(window) {
                continue;
            }
            self.shared.hanging.push(window.id);
            if !window.is_shown(server) || self.switcher.open {
                continue;
            }
            let (app, entry) = self.shared.entries.app_of(window);
            let name = entry.map_or_else(|| window.title(), |it| it.name.clone());
            let area = Area::new(Id::unique(("hangs", window.id)))
                .order(Order::Foreground)
                .pivot(Align2::CENTER_CENTER)
                .fixed_pos(window.frame_rect(server).center());
            let frame = Frame::window(&ctx.global_style()).inner_margin(18);
            area.show(ctx, |ui| {
                frame.show(ui, |ui| {
                    ui.set_max_width(300.0);
                    ui.label(format!("{name} isn't responding"));
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().interact_size.y = 40.0;
                        if ui.button("Wait").clicked() {
                            patient.push(client.surface.clone());
                        }
                        if ui.button("Force quit").clicked() {
                            self.shared.actions.push(Action::ForceQuit(app));
                        }
                    });
                });
            });
        }
        for surface in patient {
            server.wait_for(&surface);
            ctx.request_repaint();
        }
    }

    pub(super) fn open_list(&mut self, server: &Server) {
        let list = Arc::new(Mutex::new(self.running(server, &[])));
        let weak = Arc::downgrade(&list);
        self.list = Some(list);
        Popup::open_id(&self.ctx, id());
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            while let Some(list) = weak.upgrade() {
                let mut apps = lock(&list).clone();
                measure(&mut apps);
                *lock(&list) = apps;
                drop(list);
                ctx.request_repaint();
                thread::sleep(PAUSE);
            }
        });
    }

    pub(super) fn show_list(&mut self, ctx: &Context, server: &Server) {
        if !Popup::is_id_open(ctx, id()) {
            self.list = None;
        }
        let Some(list) = &self.list else {
            return;
        };
        let mut apps = lock(list);
        *apps = self.running(server, &apps);
        let screen = server.in_sight(server.pointer_screen());
        let room = screen.size() - vec2(64.0, 120.0);
        let middle = RectAlign {
            parent: Align2::CENTER_CENTER,
            child: Align2::CENTER_CENTER,
        };
        let shared = &mut self.shared;
        Popup::new(id(), ctx.clone(), screen, LayerId::background())
            .open_memory(None)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .align(middle)
            .frame(Frame::window(&ctx.global_style()).inner_margin(18))
            .show(|ui| {
                ui.set_width(WIDTH.min(room.x));
                ui.heading("Force quit");
                ui.add_space(8.0);
                if apps.is_empty() {
                    ui.weak("No Linux app is open");
                }
                ScrollArea::vertical().max_height(room.y).show(ui, |ui| {
                    for app in apps.iter() {
                        let entry = shared.entries.get(&app.id).cloned();
                        let name = entry.as_ref().map_or(&app.id, |it| &it.name);
                        let icon = entry.as_ref().map_or("", |it| &it.icon);
                        if row(ui, icon, name, app) {
                            shared.actions.push(Action::ForceQuit(app.id.clone()));
                        }
                    }
                });
            });
    }
}

/// Returns whether the app shall end.
fn row(ui: &mut Ui, icon: &str, name: &str, app: &App) -> bool {
    let size = vec2(ui.available_width(), 48.0);
    let layout = Layout::right_to_left(Align::Center);
    let ends = |ui: &mut Ui| {
        ui.spacing_mut().interact_size.y = 36.0;
        let ends = ui.button("Force quit").clicked();
        ui.add_space(8.0);
        let mut takes = String::new();
        if app.memory > 0 {
            takes = words::size(app.memory);
            if let Some(busy) = app.busy {
                takes += &format!(", {:.0}%", busy * 100.0);
            }
        }
        let left = Layout::left_to_right(Align::Center);
        ui.with_layout(left, |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
            pictures::paint(ui.painter(), &[icon], name, rect);
            let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
            let palette = theme::palette(ui.visuals());
            let (upper, lower) = rect.split_top_bottom_at_fraction(0.5);
            let (bottom, top) = (Align2::LEFT_BOTTOM, Align2::LEFT_TOP);
            widgets::text(ui, upper, bottom, name, theme::font(), palette.text);
            widgets::text(ui, lower, top, takes, theme::small_font(), palette.muted);
        });
        ends
    };
    ui.allocate_ui_with_layout(size, layout, ends).inner
}
