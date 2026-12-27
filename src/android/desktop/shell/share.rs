//! Where the user chooses what others see in a call.

use egui::{
    emath::TSTransform, vec2, Align, Align2, Context, Id, Key, Layout, Popup, Rect, ScrollArea,
    Sense, Ui, Vec2,
};

use super::{icons, spaces, theme, widgets, Action, Shared, Shell};
use crate::android::desktop::{
    capture::View,
    dbus::portal::{Ask, SCREEN, WINDOW},
    server::{Screen, Server},
};

const WIDTH: f32 = 660.0;
/// The least that a picture is wide, but there are always two side by side.
const TILE: f32 = 190.0;
const GAP: f32 = 8.0;
/// Of the line with the name below a picture.
const LABEL: f32 = 30.0;

/// Open as long as there is one. The app hears that the user doesn't want to if it goes away.
pub struct Picker {
    pub ask: Ask,
    chosen: Option<View>,
}

fn id() -> Id {
    Id::unique("share")
}

/// What the portal of wlroots calls it.
fn choice(view: View, server: &Server) -> String {
    match view {
        View::Screen(id) => format!("Monitor: {}", server.screen(id).name),
        View::Window(id) => format!("Window: {id}"),
    }
}

/// What there is of the kinds that the app can take.
fn views(kinds: i64, server: &Server) -> Vec<View> {
    let screens = server.screens.iter().map(|it| View::Screen(it.id));
    let screens = screens.filter(|_| kinds & SCREEN != 0);
    let windows = server.main_windows().into_iter();
    let windows = windows.map(|it| View::Window(it.id));
    let windows = windows.filter(|_| kinds & WINDOW != 0);
    screens.chain(windows).collect()
}

impl Shell {
    pub(super) fn pick(&mut self, ask: Ask, server: &mut Server) {
        let mut known = views(ask.kinds(), server).into_iter();
        if let Some(view) = known.find(|it| ask.goes_on_with(&choice(*it, server))) {
            return self.share(ask, view, server);
        }
        self.picker = Some(Picker { ask, chosen: None });
        server.close_popups(None);
        self.launcher.open = false;
        self.switcher.open = false;
        self.menus_on = server.pointer_screen().id;
        Popup::open_id(&self.ctx, id());
    }

    pub(super) fn show_picker(&mut self, ctx: &Context, server: &Server) {
        self.picker.take_if(|_| !Popup::is_id_open(ctx, id()));
        let Some(picker) = &mut self.picker else {
            return;
        };
        let views = views(picker.ask.kinds(), server);
        // Its window may have closed since.
        picker.chosen.take_if(|it| !views.contains(it));
        let shared = &mut self.shared;
        let mut done = None;
        let screen = server.screen(self.menus_on);
        let sight = server.in_sight(screen);
        widgets::dialog(ctx, id(), sight, WIDTH, |ui, height| {
            ui.heading("Choose what to share");
            ui.add_space(8.0);
            let shares = ScrollArea::vertical()
                .max_height(height - 60.0)
                .show(ui, |ui| picker.tiles(ui, server, screen, shared, &views))
                .inner;
            ui.add_space(12.0);
            ui.spacing_mut().interact_size.y = 40.0;
            let row = vec2(ui.available_width(), 40.0);
            let layout = Layout::right_to_left(Align::Center);
            ui.allocate_ui_with_layout(row, layout, |ui| {
                let share = ui.add_enabled_ui(picker.chosen.is_some(), |ui| {
                    widgets::primary_button(ui, "Share").clicked()
                });
                if ui.button("Cancel").clicked() {
                    done = Some(None);
                }
                if share.inner || shares {
                    done = Some(picker.chosen);
                }
            });
        });
        let Some(chosen) = done else {
            return;
        };
        Popup::close_id(ctx, id());
        if let Some((picker, view)) = self.picker.take().zip(chosen) {
            self.share(picker.ask, view, server);
        }
    }

    fn share(&mut self, ask: Ask, view: View, server: &Server) {
        let kind = match view {
            View::Screen(_) => SCREEN,
            View::Window(id) => {
                if server.find(id).is_some_and(|it| !it.is_shown(server)) {
                    self.shared.actions.push(Action::Raise(id));
                }
                WINDOW
            }
        };
        ask.share(kind, choice(view, server));
    }
}

impl Picker {
    /// Returns whether to share what is chosen at once.
    fn tiles(
        &mut self,
        ui: &mut Ui,
        server: &Server,
        screen: &Screen,
        shared: &Shared,
        views: &[View],
    ) -> bool {
        let across = ((ui.available_width() + GAP) / (TILE + GAP))
            .floor()
            .max(2.0);
        let width = (ui.available_width() + GAP) / across - GAP;
        let across = across as usize;
        let size = vec2(width, width * 0.62 + LABEL);

        let steps = [
            (Key::ArrowLeft, -1),
            (Key::ArrowRight, 1),
            (Key::ArrowUp, -(across as isize)),
            (Key::ArrowDown, across as isize),
        ];
        let pressed = |key| ui.input(|it| it.key_pressed(key));
        let step = steps.into_iter().find(|(key, _)| pressed(*key));
        if let Some((_, step)) = step {
            let now = views.iter().position(|it| Some(*it) == self.chosen);
            let next = now.map_or(Some(0), |it| it.checked_add_signed(step));
            let next = next.and_then(|it| views.get(it));
            self.chosen = next.copied().or(self.chosen);
        }
        // Or it presses the button that has the focus.
        let mut shares = pressed(Key::Enter) && ui.memory(|it| it.focused().is_none());

        ui.spacing_mut().item_spacing = Vec2::splat(GAP);
        for row in views.chunks(across) {
            ui.horizontal(|ui| {
                for view in row {
                    let (tile, response) = ui.allocate_exact_size(size, Sense::click());
                    if response.clicked() {
                        self.chosen = Some(*view);
                    }
                    shares |= response.double_clicked();
                    let chosen = self.chosen == Some(*view);
                    if chosen && step.is_some() {
                        response.scroll_to_me(None);
                    }
                    let palette = theme::palette(ui.visuals());
                    widgets::ground(ui, &response, tile, palette.text, chosen);
                    let (above, label) = tile
                        .shrink(8.0)
                        .split_top_bottom_at_y(tile.bottom() - LABEL);
                    let icon = Align2::LEFT_CENTER.align_size_within_rect(Vec2::splat(18.0), label);
                    let name = match *view {
                        View::Screen(id) => {
                            let of = server.screen(id);
                            let rect = fit(of.size(), above);
                            spaces::picture(ui, server, of, shared, of.space, rect);
                            icons::paint(ui, "display", icon.center(), 18.0, palette.text);
                            of.name.clone()
                        }
                        View::Window(id) => {
                            let Some(window) = server.find(id) else {
                                continue;
                            };
                            let frame = window.frame_rect(server);
                            let rect = fit(frame.size(), above);
                            let scale = rect.width() / frame.width();
                            let corner = rect.min.to_vec2() - frame.min.to_vec2() * scale;
                            let small = TSTransform::new(corner, scale);
                            let painter = ui.painter_at(rect.intersect(ui.clip_rect()));
                            spaces::window_picture(
                                ui, &painter, server, screen, shared, window, small,
                            );
                            widgets::window_icon(ui, shared, window, icon);
                            window.title()
                        }
                    };
                    let text = label.with_min_x(icon.right() + 8.0);
                    let font = theme::font();
                    widgets::text(ui, text, Align2::LEFT_CENTER, name, font, palette.text);
                }
            });
        }
        shares && self.chosen.is_some()
    }
}

/// As large as there is room, in the middle.
fn fit(size: Vec2, room: Rect) -> Rect {
    let scale = (room.size() / size).min_elem();
    Align2::CENTER_CENTER.align_size_within_rect(size * scale, room)
}
