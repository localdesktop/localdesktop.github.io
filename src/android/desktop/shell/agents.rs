//! What the user sees of agents: a sign in the bar for each, their question and their pointer.

use std::time::{Duration, Instant};

use egui::{
    pos2, vec2, Align2, Area, Color32, Context, Frame, Id, LayerId, Order, Painter, Popup, Pos2,
    Rect, Stroke, Ui, Vec2,
};

use super::{bar, icons, theme, widgets, Action, Shared, Shell};
use crate::android::desktop::{agents::Access, server::Server, windows::WindowId};

/// A tap that was meant for something else doesn't answer the question.
const PAUSE: Duration = Duration::from_millis(500);
/// Of the ring where an agent clicked.
const RING: Duration = Duration::from_millis(400);
/// Of the arrow, and where its tip is.
const SIZE: f32 = 26.0;
const TIP: Vec2 = vec2(5.0, 3.0);

/// One for each agent that has a screen, and one as long as they may not ask for the user's.
pub(super) fn signs(ui: &mut Ui, shared: &mut Shared) {
    let sign = |ui: &mut Ui, id: u32, color: Color32| {
        let button = bar::button(ui, ("agent", id), 36.0);
        icons::paint(ui, "pointer", button.rect.center(), 18.0, color);
        button
    };
    let agents = &mut shared.agents;
    let (mut stopped, mut again, mut is_open) = (None, false, false);
    for agent in &agents.all {
        if agent.screen.is_none() && agent.access != Access::Allowed {
            continue;
        }
        let button = sign(ui, agent.id, agent.color);
        let menu = Popup::menu(&button).gap(2.0).show(|ui| {
            ui.label(&agent.name);
            widgets::menu_gap(ui);
            if agent.screen.is_some() && widgets::menu_item(ui, "Show screen") {
                shared.actions.push(Action::ShowAgent(agent.id));
            }
            if widgets::menu_item(ui, "Stop") {
                stopped = Some(agent.id);
            }
        });
        is_open |= menu.is_some();
        button.on_hover_text(&agent.name);
    }
    if agents.is_off {
        let button = sign(ui, 0, theme::LIGHT.gamma_multiply(0.5));
        let menu = Popup::menu(&button).gap(2.0).show(|ui| {
            again = widgets::menu_item(ui, "Let agents ask again");
        });
        is_open |= menu.is_some();
        button.on_hover_text("Agents are stopped");
    }
    agents.menu_open |= is_open;
    if let Some(agent) = stopped {
        agents.stop(agent);
        ui.ctx().request_repaint();
    }
    if again {
        agents.let_ask_again();
        ui.ctx().request_repaint();
    }
}

/// The arrow of an agent at this place, with its name.
pub fn pointer(painter: &Painter, at: Pos2, name: &str, color: Color32, clicked: Option<Instant>) {
    let ctx = painter.ctx();
    let clicked = clicked.map(|it| it.elapsed()).filter(|it| *it < RING);
    if let Some(time) = clicked {
        let part = time.as_secs_f32() / RING.as_secs_f32();
        let line = Stroke::new(2.5, color.gamma_multiply(1.0 - part));
        painter.circle_stroke(at, 6.0 + 16.0 * part, line);
        ctx.request_repaint();
    }
    let shade = &color.to_hex()[..7];
    let arrow = || {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 26 26"><path d="M5 3v17l4.4-4.1 2.9 6.4 3-1.3-2.9-6.4 6-.5z" fill="{shade}" stroke="#fff" stroke-width="2.6" stroke-linejoin="round" paint-order="stroke"/></svg>"##
        )
        .into_bytes()
    };
    let arrow = icons::svg(ctx, &format!("agent {shade}"), arrow, SIZE);
    let rect = Rect::from_min_size(at - TIP, Vec2::splat(SIZE));
    let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    painter.image(arrow.id(), rect, whole, Color32::WHITE);

    let text = theme::text_on(color);
    let name = painter.layout_no_wrap(name.into(), theme::small_font(), text);
    let (size, room) = (name.size() + vec2(12.0, 6.0), painter.clip_rect());
    // Above, where menus don't open, or below at the top of the screen.
    let mut corner = at + vec2(12.0, -8.0 - size.y);
    if corner.y < room.top() {
        corner.y = at.y + SIZE;
    }
    corner.x = corner.x.min(room.right() - size.x);
    painter.rect_filled(Rect::from_min_size(corner, size), 6.0, color);
    painter.galley(corner + vec2(6.0, 3.0), name, text);
}

impl Shell {
    pub(super) fn agents(&mut self, ctx: &Context, server: &Server) {
        let shared = &mut self.shared;
        let screen = server.pointer_screen();
        let turn = shared.agents.turn.as_ref();
        if let Some(turn) = turn {
            let agent = shared.agents.all.iter().find(|it| it.id == turn.agent);
            let layer = LayerId::new(Order::Tooltip, Id::unique("pointer of an agent"));
            let painter = ctx.layer_painter(layer).with_clip_rect(screen.rect());
            if let Some(agent) = agent {
                let at = server.seat.pointer;
                pointer(&painter, at, &agent.name, agent.color, turn.clicked);
            }
        }
        // The bar isn't there to stop it.
        if turn.is_some() && server.in_sight(screen).top() == 0.0 {
            Area::new(Id::unique("signs of agents"))
                .order(Order::Foreground)
                .pivot(Align2::RIGHT_TOP)
                .fixed_pos(screen.rect().right_top() + vec2(-theme::GAP, theme::GAP))
                .show(ctx, |ui| {
                    let frame = Frame::new().fill(theme::PANEL).corner_radius(theme::CORNER);
                    frame.show(ui, |ui| ui.horizontal(|ui| signs(ui, shared)));
                });
        }

        let Some(agent) = shared.agents.asking() else {
            return;
        };
        let (Access::Asked(since), id) = (agent.access, agent.id) else {
            return;
        };
        let mut answer = None;
        let screen = screen.rect();
        Area::new(Id::unique("question of an agent"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(screen.center_top() + vec2(0.0, bar::HEIGHT + theme::GAP))
            .constrain_to(screen)
            .show(ctx, |ui| {
                let frame = Frame::window(&ctx.global_style()).inner_margin(18);
                frame.show(ui, |ui| {
                    ui.set_width(360f32.min(screen.width() - 2.0 * theme::GAP - 36.0));
                    ui.heading(format!("{} wants to use your screen", agent.name));
                    ui.add_space(6.0);
                    ui.label(
                        "It can see it, use the mouse and keyboard, and read what you copied.",
                    );
                    ui.add_space(12.0);
                    let rest = PAUSE.saturating_sub(since.elapsed());
                    if !rest.is_zero() {
                        ctx.request_repaint_after(rest);
                        ui.disable();
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().interact_size.y = 40.0;
                        for (text, yes) in [("Don't allow", false), ("Allow", true)] {
                            if ui.button(text).clicked() {
                                answer = Some(yes);
                            }
                        }
                    });
                });
            });
        if let Some(yes) = answer {
            shared.agents.allow(id, yes);
            ctx.request_repaint();
        }
    }

    /// Show the screen of an agent in a window.
    pub(super) fn show_agent(&mut self, id: u32, server: &mut Server) {
        let agent = self.shared.agents.find(id);
        let Some(screen) = agent.and_then(|it| it.screen.clone()) else {
            return;
        };
        let window: Option<WindowId> = screen.borrow().window;
        match window.filter(|it| server.find(*it).is_some()) {
            Some(window) => server.raise(window),
            // Without an app id, it is called what its title says.
            None => {
                let window = server.open_app("", screen.clone());
                screen.borrow_mut().window = Some(window);
            }
        }
    }
}
