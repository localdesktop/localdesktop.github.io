//! Windows: their title bars, edges, content, and how they come and go.

use std::{collections::HashMap, time::Instant};

use egui::{
    emath::{easing, TSTransform},
    epaint::RectShape,
    layers::PaintList,
    lerp, pos2, vec2, Align2, AreaState, Color32, Context, CornerRadius, CursorIcon, Id, Painter,
    Popup, Pos2, Rect, Sense, Stroke, StrokeKind, TextureId, Ui, UiBuilder, Vec2,
};
use wayland_server::protocol::wl_surface::WlSurface;

use super::{
    icons, layer,
    layout::{Chrome, TOOLBAR},
    theme, widgets, Action, Shared, Shell,
};
use crate::android::desktop::{
    capture::View,
    server::{Screen, Server},
    settings::Settings,
    windows::{Content, Edges, Grab, Placement, Window, WindowId, NARROW},
    REACH, TOUCH_REACH,
};

/// Seconds for a window to come, go or change its size.
const ANIMATION: f32 = 0.16;
/// How far from the corner of a window both of its sides can be grabbed.
const CORNER_REACH: f32 = 18.0;
/// How wide the buttons of windows are, like those of Windows.
const BUTTON: f32 = 42.0;
/// Like those of the Mac, and how far apart their centers are.
const CONTROL: f32 = 14.0;
const CONTROL_STEP: f32 = 22.0;
/// Their colors, and those of their symbols.
pub const CONTROLS: [(Color32, Color32); 3] = [
    (
        Color32::from_rgb(0xf4, 0x5f, 0x57),
        Color32::from_rgb(0x8a, 0x0a, 0x08),
    ),
    (
        Color32::from_rgb(0xf7, 0xbd, 0x2e),
        Color32::from_rgb(0xa0, 0x43, 0x08),
    ),
    (
        Color32::from_rgb(0x46, 0xc3, 0x4a),
        Color32::from_rgb(0x08, 0x5c, 0x10),
    ),
];

/// How windows look right now, which is behind what they are while they move.
#[derive(Default)]
pub struct Looks {
    looks: HashMap<WindowId, Look>,
    preview: Preview,
}

/// Which window was last dragged to where letting go of it changes its size, and to which.
type Preview = Option<(WindowId, Rect)>;

struct Look {
    frame: Rect,
    /// Where it was drawn last, which is not `frame` among all windows.
    drawn: Rect,
    title_bar: f32,
    outlined: bool,
    placement: Placement,
    /// Where it started to change its size, and when.
    from: Option<(Rect, f64)>,
    pictures: Vec<Picture>,
}

/// A part of a client's window.
struct Picture {
    texture: TextureId,
    uv: Rect,
    /// Relative to the corner of the window.
    rect: Rect,
}

impl Shell {
    pub(super) fn windows(&mut self, ctx: &Context, server: &mut Server) {
        let animate = |window: &Window, shown: bool| {
            ctx.animate_bool_with_time(Id::unique(("shown", window.id)), shown, ANIMATION)
        };
        let looks = &self.looks.looks;
        let windows: Vec<_> = server
            .windows
            .iter()
            // It starts from nothing, in the pass after this.
            .map(|it| animate(it, it.is_open() && looks.contains_key(&it.id)))
            .collect();
        let all_shown = self.shows_all_windows();
        // What is below one that fills the screen can only be seen while that moves.
        let mut filled = Vec::new();
        let mut visible = Vec::new();
        for (window, shown) in server.windows.iter().zip(windows).rev() {
            let desktop = window.desktop();
            let held = server.grab.is_some_and(|it| it.window() == window.id);
            let aside = match held {
                true => Some(0.0),
                false => self.slides.aside(desktop),
            };
            let is_seen = all_shown || server.is_watched(View::Window(window.id));
            let aside = aside.filter(|_| is_seen || !filled.contains(&desktop));
            visible.extend(aside.map(|it| (window, shown, it)));
            let look = looks.get(&window.id).filter(|_| shown == 1.0);
            if look.is_some_and(|it| it.from.is_none() && it.placement.fills_screen()) {
                filled.push(desktop);
            }
        }
        self.bar.covered.clear();
        self.pictures.clear();
        for (window, shown, aside) in visible.into_iter().rev() {
            let known = self.looks.looks.contains_key(&window.id);
            if known && (shown > 0.0 || (all_shown && window.mapped)) {
                self.window(ctx, server, window, shown, aside);
                let view = View::Window(window.id);
                let is_seen = server.is_watched(view) || self.asked_picture(server) == Some(view);
                // Not while it fades away, so that the last picture stays.
                if is_seen && window.is_open() && matches!(window.content, Content::App(_)) {
                    let corner = self.looks.looks[&window.id].frame.min;
                    let by = TSTransform::from_translation(-corner.to_vec2());
                    let mut shapes: Vec<_> = ctx.graphics(|it| {
                        let shapes = it.get(layer(window.id)).into_iter();
                        shapes.flat_map(PaintList::all_entries).cloned().collect()
                    });
                    shapes.iter_mut().for_each(|it| it.transform(by));
                    self.pictures.insert(window.id, shapes);
                }
            } else if window.is_open() && !is_behind(ctx, server, window) {
                let frame = window.frame_rect(server);
                self.looks.looks.insert(window.id, Look::new(window, frame));
                ctx.request_repaint();
            }
        }
        for window in std::mem::take(&mut server.closed) {
            let shown = animate(&window, false);
            let aside = self.slides.aside(window.desktop());
            if let Some(aside) = aside.filter(|_| shown > 0.0) {
                self.window(ctx, server, &window, shown, aside);
                server.closed.push(window);
            } else {
                self.looks.looks.remove(&window.id);
            }
        }
    }

    /// `aside`: see `Slides::aside`.
    fn window(&mut self, ctx: &Context, server: &Server, window: &Window, shown: f32, aside: f32) {
        let id = window.id;
        let screen = server.screen(window.screen);
        let Some(look) = self.looks.looks.get_mut(&id) else {
            return;
        };
        let closed = !server.windows.iter().any(|it| it.id == id);
        if !closed {
            look.update(ctx, server, window);
        }
        let frame = look.frame;
        let layer = layer(id);
        let overview = self.switcher.part;
        let interactable = shown == 1.0 && overview == 0.0 && aside == 0.0;
        ctx.memory_mut(|memory| {
            let around = frame.expand(TOUCH_REACH);
            let state = AreaState {
                pivot_pos: Some(around.min),
                pivot: Align2::LEFT_TOP,
                size: Some(around.size()),
                interactable,
                last_became_visible_at: None,
            };
            memory.areas_mut().set_state(layer, state);
        });
        // It grows out of its middle, and shrinks into the dock when it is minimized.
        let eased = easing::cubic_out(shown);
        let full = if closed { look.drawn } else { frame };
        let hidden = if window.minimized {
            Rect::from_center_size(self.dock.place(server, window), full.size() * 0.1)
        } else {
            Rect::from_center_size(full.center(), full.size() * 0.94)
        };
        let mut drawn = hidden.lerp_towards(&full, eased);
        let mut opacity = eased;
        if let Some(moves) = self.switcher.moves(server, id).filter(|_| !closed) {
            drawn = drawn.lerp_towards(&(moves * frame), overview);
            opacity = opacity.max(overview);
        }
        if !closed {
            look.drawn = drawn;
        }
        if drawn.top() < screen.panel - 1.0 {
            self.bar.covered.push(screen.id);
        }
        drawn = drawn.translate(vec2(aside * screen.size().x, 0.0));
        let scale = drawn.width() / frame.width();
        let corner = drawn.min.to_vec2() - frame.min.to_vec2() * scale;
        let moves = TSTransform::new(corner, scale);
        ctx.set_transform_layer(layer, moves);

        let builder = UiBuilder::new().layer_id(layer).max_rect(frame);
        let mut ui = Ui::new(ctx.clone(), Id::unique(("window", id)), builder);
        let floats = look.placement == Placement::Floating;
        let pushed = self.switcher.pushed(server, id).is_some();
        // The others don't reach into the next screen, not even with their shadow.
        ui.set_clip_rect(match pushed || (floats && aside == 0.0) {
            true => Rect::EVERYTHING,
            false => moves.inverse() * screen.rect(),
        });
        ui.set_opacity(opacity);
        // So that nothing below gets the clicks on its empty parts.
        ui.interact(frame, ui.scope_id().with("frame"), Sense::hover());
        let focused = server.focus == Some(id) && !closed;
        let app = match &window.content {
            Content::App(app) => Some(app),
            Content::Client(_) => None,
        };
        let has_bar = look.title_bar > 0.0;
        let decorated = has_bar || app.is_some();
        let framed = decorated || !floats;
        let outlined = look.outlined;
        let height = if has_bar { look.title_bar } else { TOOLBAR };
        let bar = frame.with_max_y(frame.top() + height);
        let content = frame.with_min_y(frame.top() + look.title_bar);
        let corner = if floats { theme::WINDOW_CORNER } else { 0 };
        if !focused {
            theme::rest(ui.visuals_mut());
        }
        let palette = theme::palette(ui.visuals());

        show_preview(&mut self.looks.preview, &ui, server, window);
        let mut resize = None;
        if outlined && !look.placement.fills_screen() {
            let shadow = if focused {
                theme::WINDOW_SHADOW
            } else {
                theme::SHADOW
            };
            ui.painter().add(shadow.as_shape(frame, corner));
            let line = Stroke::new(1.0 / screen.scale, palette.text.gamma_multiply(0.2));
            ui.painter()
                .rect_stroke(frame, corner, line, StrokeKind::Outside);
            if floats && window.is_resizable() {
                resize = edges(&ui, id, frame);
            }
        }
        let fill = match app {
            Some(app) => app.borrow().color().unwrap_or(palette.paper),
            None => palette.side,
        };
        if framed {
            ui.painter().rect_filled(frame, corner, fill);
        }
        if decorated {
            // Before the content, which can have buttons there.
            title_bar(&ui, server, window, bar, &mut self.shared);
        }
        let painter = match framed {
            true => ui.painter_at(content.intersect(ui.clip_rect())),
            false => ui.painter().clone(),
        };
        for picture in &look.pictures {
            let rect = picture.rect.translate(frame.min.to_vec2());
            let round = |at: Pos2, end: Pos2| match outlined && at.distance(end) < 1.0 {
                true => corner,
                false => 0,
            };
            let corners = CornerRadius {
                nw: round(rect.left_top(), frame.left_top()),
                ne: round(rect.right_top(), frame.right_top()),
                sw: round(rect.left_bottom(), frame.left_bottom()),
                se: round(rect.right_bottom(), frame.right_bottom()),
            };
            let shape = RectShape::filled(rect, corners, Color32::WHITE);
            painter.add(shape.with_texture(picture.texture, picture.uv));
        }
        let mac = self.shared.settings.mac_buttons;
        let buttons = Buttons::new(window, mac, frame.width());
        let (left, right) = buttons.reach(bar);
        if let Some(app) = app {
            let mut ui = ui.new_child(UiBuilder::new().id_salt("content").max_rect(content));
            ui.shrink_clip_rect(content);
            let chrome = Chrome {
                focused: focused && !self.covers_windows(),
                dragged: self.shared.drag.as_ref().is_some_and(|it| it.window == id),
                corner,
                left,
                right,
            };
            app.borrow_mut().ui(&mut ui, &mut self.shared, chrome);
        }
        let color = theme::text_on(fill);
        if decorated {
            let actions = &mut self.shared.actions;
            buttons.show(&ui, bar, corner, color, focused, actions);
        }
        if has_bar {
            let left = bar.left() + left.max(12.0);
            let room = bar.right() - right.max(12.0) - left;
            let color = color.gamma_multiply(if focused { 0.8 } else { 0.5 });
            let text = widgets::line(&ui, window.title(), theme::bold(13.0), color, room);
            let mut at = pos2(left, bar.center().y - text.size().y / 2.0);
            if mac {
                let end = left + room - text.size().x;
                at.x = (bar.center().x - text.size().x / 2.0).min(end).max(left);
            }
            ui.painter().galley(at, text, color);
        }
        // After the title bar, which also takes what is close to it.
        self.shared.actions.extend(resize);
        // The popups of a client come last, over its title bar.
        for (popup, place) in server.popups_of(id) {
            paint_surface(ui.painter(), server, screen, popup, place);
        }
    }
}

/// What can be done with the row at the top of a window.
fn title_bar(ui: &Ui, server: &Server, window: &Window, bar: Rect, shared: &mut Shared) {
    let id = window.id;
    let response = ui.interact(bar, ui.scope_id().with("title"), Sense::click());
    if response.is_pointer_button_down_on() && ui.input(|it| it.pointer.primary_pressed()) {
        shared.actions.push(Action::Move(id));
    }
    if response.double_clicked() {
        shared.actions.push(Action::Place(id, Placement::Maximized));
    }
    Popup::context_menu(&response)
        .show(|ui| menu_items(ui, server, &shared.settings, window, &mut shared.actions));
}

/// The buttons of a window, from its edge inwards: like the Mac at the left, or like Windows at the
/// right.
struct Buttons {
    mac: bool,
    /// How wide each of them is.
    step: f32,
    /// With their symbols, and whether they can be used.
    all: [(&'static str, bool, Action); 3],
}

impl Buttons {
    fn new(window: &Window, mac: bool, room: f32) -> Self {
        let step = if mac { CONTROL_STEP } else { BUTTON };
        let zoom = match window.placement {
            Placement::Maximized => "restore",
            _ => "maximize",
        };
        let id = window.id;
        let resize = Action::Place(id, Placement::Maximized);
        let mut all = [
            ("close", true, Action::Close(id)),
            ("minus", window.parent.is_none(), Action::Minimize(id)),
            (zoom, window.is_resizable(), resize),
        ];
        if !mac {
            all.swap(1, 2);
        }
        Self {
            mac,
            // Some X11 windows are tiny.
            step: step.min(room / 4.0),
            all,
        }
    }

    /// How much of the bar they take, at its left and its right.
    fn reach(&self, bar: Rect) -> (f32, f32) {
        if self.mac {
            return (bar.height() / 2.0 + 3.0 * self.step, 0.0);
        }
        let shown = self.all.iter().filter(|it| it.1).count();
        (0.0, shown as f32 * self.step)
    }

    /// `color` is that of text on the bar.
    fn show(
        self,
        ui: &Ui,
        bar: Rect,
        corner: u8,
        color: Color32,
        focused: bool,
        actions: &mut Vec<Action>,
    ) {
        let size = vec2(self.step, bar.height());
        let mut at = match self.mac {
            true => bar.left_center() + vec2(bar.height() / 2.0, 0.0),
            false => bar.right_center() - vec2(self.step / 2.0, 0.0),
        };
        for ((symbol, enabled, action), colors) in self.all.into_iter().zip(CONTROLS) {
            if !self.mac && !enabled {
                continue;
            }
            let mut rect = Rect::from_center_size(at, size);
            let is_first = symbol == "close";
            if self.mac {
                // Fingers need more than what can be seen.
                match symbol {
                    "close" => rect.min.x = bar.left(),
                    "minus" => {}
                    _ => rect.max.x += self.step / 2.0,
                }
            }
            let response = ui.interact(rect, ui.scope_id().with(symbol), Sense::click());
            let pressed = response.is_pointer_button_down_on();
            if self.mac {
                let (fill, line) = match focused && enabled {
                    true => colors,
                    false => (color.gamma_multiply(0.18), color.gamma_multiply(0.45)),
                };
                icons::paint_mac(ui, "circle", at, CONTROL, fill);
                if enabled {
                    icons::paint_mac(ui, symbol, at, CONTROL, line);
                }
                if enabled && pressed {
                    let shade = Color32::from_black_alpha(50);
                    icons::paint_mac(ui, "circle", at, CONTROL, shade);
                }
                at.x += self.step;
            } else {
                let hovered = ui.ctx().animate_bool(response.id, response.hovered());
                let part = if pressed { 1.0 } else { hovered };
                let line = color.gamma_multiply(if focused { 1.0 } else { 0.6 });
                let (fill, line) = match is_first {
                    true => (theme::RED, line.lerp_to_gamma(theme::LIGHT, part)),
                    false => (color.gamma_multiply(0.12), line),
                };
                let corners = CornerRadius {
                    ne: if is_first { corner } else { 0 },
                    ..CornerRadius::ZERO
                };
                let fill = fill.gamma_multiply(part);
                ui.painter().rect_filled(rect, corners, fill);
                icons::paint(ui, symbol, at, 14.0, line);
                at.x -= self.step;
            }
            if enabled && response.clicked() {
                actions.push(action);
            }
        }
    }
}

/// Where the window goes once the pointer lets go of it, below the window.
fn show_preview(preview: &mut Preview, ui: &Ui, server: &Server, dragged: &Window) {
    let (ctx, window) = (ui.ctx(), dragged.id);
    let target = match server.grab {
        Some(Grab::Move {
            window: id,
            snap: Some(placement),
            ..
        }) if id == window => Some(server.place_rect(dragged, placement)),
        _ => None,
    };
    let last = preview.filter(|(id, _)| *id == window);
    let Some(rect) = target.or(last.map(|(_, rect)| rect)) else {
        return;
    };
    *preview = Some((window, rect));
    let id = Id::unique(("snap preview", window));
    let shown = ctx.animate_bool_with_time(id, target.is_some(), ANIMATION);
    let seconds = if shown > 0.0 { ANIMATION } else { 0.0 };
    let rect = glide(ctx, id, rect, seconds).shrink(lerp(40.0..=8.0, shown));
    let accent = theme::palette(ui.visuals()).accent;
    let fill = accent.gamma_multiply(0.3 * shown);
    let line = Stroke::new(2.0, accent.gamma_multiply(shown));
    ui.painter()
        .rect(rect, theme::CORNER, fill, line, StrokeKind::Inside);
    if target.is_none() && shown == 0.0 {
        *preview = None;
    }
}

impl Look {
    fn new(window: &Window, frame: Rect) -> Self {
        Self {
            frame,
            drawn: frame,
            title_bar: 0.0,
            outlined: false,
            placement: window.placement,
            from: None,
            pictures: Vec::new(),
        }
    }

    fn update(&mut self, ctx: &Context, server: &Server, window: &Window) {
        if is_behind(ctx, server, window) {
            return;
        }
        let now = ctx.input(|it| it.time);
        let screen = server.screen(window.screen);
        if self.placement != window.placement {
            self.placement = window.placement;
            self.from = Some((self.frame, now));
        }
        self.title_bar = window.title_bar(server);
        self.outlined = window.outlined(server);
        // Whole pixels before it moves up by some, or its size would change on the way.
        let rest = screen.snap_rect(window.rest_rect(server));
        self.frame = rest.translate(vec2(0.0, -server.pan));
        if let Some((from, start)) = self.from {
            let part = (now - start) as f32 / ANIMATION;
            if part < 1.0 && !server.grab.is_some() {
                let part = easing::cubic_out(part);
                self.frame = from.lerp_towards(&self.frame, part);
                ctx.request_repaint();
            } else {
                self.from = None;
            }
        }

        self.pictures.clear();
        let Content::Client(client) = &window.content else {
            return;
        };
        let geometry = server.geometry(&client.surface);
        let origin = self.frame.min + vec2(0.0, self.title_bar);
        let room = self.frame.size() - vec2(0.0, self.title_bar);
        let stretch = match self.from {
            Some(_) => room / geometry.size().max(vec2(1.0, 1.0)),
            None => Vec2::splat(window.shrink(server)),
        };
        let start = TSTransform::from_translation(-geometry.min.to_vec2());
        server.visit(&client.surface, start, &mut |_, surface, place| {
            if let Some(picture) = surface.picture {
                let min = origin + place.translation * stretch;
                let rect = Rect::from_min_size(min, surface.size * stretch);
                let rect = screen.snap_rect(rect);
                self.pictures.push(Picture {
                    texture: picture.texture,
                    uv: surface.uv(),
                    rect: rect.translate(-self.frame.min.to_vec2()),
                });
            }
        });
    }
}

/// Whether it still draws at its new size, and stays as it was until then.
fn is_behind(ctx: &Context, server: &Server, window: &Window) -> bool {
    let until = server.waits_until(window);
    if let Some(until) = until {
        ctx.request_repaint_after(until.saturating_duration_since(Instant::now()));
    }
    until.is_some()
}

/// Everything a client drew on this surface and those that belong to it.
pub fn paint_surface(
    painter: &Painter,
    server: &Server,
    screen: &Screen,
    root: &WlSurface,
    place: TSTransform,
) {
    server.visit(root, place, &mut |_, surface, place| {
        if let Some(picture) = surface.picture {
            let rect = place * Rect::from_min_size(Pos2::ZERO, surface.size);
            let rect = screen.snap_rect(rect);
            painter.image(picture.texture, rect, surface.uv(), Color32::WHITE);
        }
    });
}

/// Follow a rectangle smoothly when it jumps.
pub fn glide(ctx: &Context, id: Id, to: Rect, seconds: f32) -> Rect {
    let part = |name, to| ctx.animate_value_with_time(id.with(name), to, seconds);
    Rect::from_min_max(
        pos2(part("left", to.left()), part("top", to.top())),
        pos2(part("right", to.right()), part("bottom", to.bottom())),
    )
}

/// What can be done with a window.
pub fn menu_items(
    ui: &mut Ui,
    server: &Server,
    settings: &Settings,
    window: &Window,
    actions: &mut Vec<Action>,
) {
    let id = window.id;
    let two_fit = ui.ctx().content_rect().width() >= NARROW;
    let mut item = |text: &str, name: &str, action: Action| {
        if widgets::menu_line(ui, None, text, settings.keys_of(name)) {
            actions.push(action);
        }
    };
    let lower = "Restore or minimize";
    if window.parent.is_none() {
        let floats = window.placement == Placement::Floating;
        let name = if floats { lower } else { "" };
        item("Minimize", name, Action::Minimize(id));
    }
    if window.is_resizable() {
        let maximized = window.placement == Placement::Maximized;
        let (text, name) = match maximized {
            true => ("Restore", lower),
            false => ("Maximize", "Maximize"),
        };
        item(text, name, Action::Place(id, Placement::Maximized));
        let halves = [("Left half", false), ("Right half", true)];
        for (text, right) in halves.into_iter().filter(|_| two_fit) {
            item(text, text, Action::Place(id, Placement::Half { right }));
        }
    }
    let here = server.screen(window.screen);
    let mut places: Vec<_> = server.spaces(here).into_iter().enumerate().collect();
    places.retain(|(_, space)| *space != window.space);
    let places = places
        .into_iter()
        .map(|(index, space)| (format!("Desktop {}", index + 1), (here.id, space)));
    let screens = server.screens.iter().filter(|it| it.id != here.id);
    let screens = screens.map(|it| (it.name.clone(), (it.id, it.space)));
    let places: Vec<_> = places.chain(screens).collect();
    if !places.is_empty() {
        widgets::submenu(ui, None, "Move to", |ui| {
            for (name, place) in places {
                if widgets::menu_item(ui, &name) {
                    actions.push(Action::MoveTo(id, place));
                }
            }
        });
    }
    let keys = settings.keys_of("Close the window");
    if widgets::menu_line(ui, None, "Close", keys) {
        actions.push(Action::Close(id));
    }
}

/// Let the sides and corners of a window be dragged.
fn edges(ui: &Ui, id: WindowId, frame: Rect) -> Option<Action> {
    let around = frame.expand(TOUCH_REACH);
    // With drags alone, egui would rather take a content that is close and wants both.
    let sense = Sense::click_and_drag();
    let inner = 2.0;
    let inside = frame.shrink(inner);
    // Not over the content, where egui gives a click to the closest button.
    let strips = [
        around.with_max_x(inside.left()),
        around.with_max_y(inside.top()),
        around.with_min_x(inside.right()),
        around.with_min_y(inside.bottom()),
    ];
    let id_of = |side: usize| ui.scope_id().with(("edge", side));
    let strips = strips.into_iter().enumerate();
    let strips = strips.map(|(side, rect)| ui.interact(rect, id_of(side), sense));
    let response = strips.reduce(|all, strip| all | strip)?;
    let at = response.hover_pos()?;
    let near = |distance: f32, reach: f32| distance < reach;
    let reach = if ui.input(|it| it.any_touches()) {
        TOUCH_REACH
    } else {
        REACH
    };
    if inside.contains(at) || !frame.expand(reach).contains(at) {
        return None;
    }
    let sides = [
        at.x - frame.left(),
        at.y - frame.top(),
        frame.right() - at.x,
        frame.bottom() - at.y,
    ];
    // Next to a corner both of its sides move.
    let on_side = sides.map(|it| near(it, inner));
    let [left, top, right, bottom] = sides.map(|it| near(it, CORNER_REACH));
    let along_x = on_side[1] || on_side[3];
    let along_y = on_side[0] || on_side[2];
    let edges = Edges {
        left: on_side[0] || (along_x && left),
        top: on_side[1] || (along_y && top),
        right: on_side[2] || (along_x && right),
        bottom: on_side[3] || (along_y && bottom),
    };
    ui.ctx().set_cursor_icon(cursor(edges));
    let pressed =
        response.is_pointer_button_down_on() && ui.input(|it| it.pointer.primary_pressed());
    pressed.then_some(Action::Resize(id, edges))
}

pub fn cursor(edges: Edges) -> CursorIcon {
    match (edges.left, edges.top, edges.right, edges.bottom) {
        (true, true, ..) | (_, _, true, true) => CursorIcon::ResizeNwSe,
        (_, true, true, _) | (true, _, _, true) => CursorIcon::ResizeNeSw,
        (true, ..) | (_, _, true, _) => CursorIcon::ResizeHorizontal,
        _ => CursorIcon::ResizeVertical,
    }
}
