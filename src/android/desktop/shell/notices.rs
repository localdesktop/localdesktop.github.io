//! What apps tell the user: cards that come in at the top, and stay in the status panel.

use std::time::{Duration, Instant};

use egui::{
    emath::easing, pos2, text::LayoutJob, vec2, Area, Context, Frame, Id, Image, Label, Margin,
    Order, Rect, Sense, Shadow, Stroke, Ui, UiBuilder,
};

use super::{theme, widgets, Action, Shared};
use crate::android::desktop::{
    dbus::{Bus, Notice, Reason, Request},
    pictures,
    server::Server,
};

const WIDTH: f32 = 360.0;
const ICON: f32 = 36.0;
const GAP: f32 = 10.0;
/// How many cards come in at once.
const AT_ONCE: usize = 3;
/// How many the status panel keeps.
const KEPT: usize = 50;
/// How far a card must be swiped to go away.
const SWIPE: f32 = 80.0;

/// The action of a card itself. The others have buttons.
const DEFAULT: &str = "default";

/// Whether a card is above the windows.
#[derive(PartialEq)]
enum Shown {
    /// Until this time of egui's clock.
    Until(f64),
    Leaving,
    No,
}

struct Card {
    notice: Notice,
    arrived: Instant,
    shown: Shown,
    /// How far a finger moved it to the side.
    swiped: f32,
    /// It leaves for good, not just to the status panel.
    closed: bool,
    /// In the status panel.
    seen: bool,
}

impl Card {
    fn stays(&self) -> bool {
        matches!(self.shown, Shown::Until(_))
    }
}

pub struct Notices {
    pub bus: Bus,
    /// The newest first.
    cards: Vec<Card>,
}

/// What the user did to a card.
enum Reaction {
    Close,
    Click,
    Act(String),
}

impl Notices {
    pub fn new(ctx: &Context) -> Self {
        Self {
            bus: Bus::new(ctx),
            cards: Vec::new(),
        }
    }

    /// How many are in the status panel that the user hasn't looked at.
    pub fn unseen(&self) -> usize {
        self.cards.iter().filter(|it| !it.seen).count()
    }

    fn add(&mut self, ctx: &Context, notice: Notice) {
        let now = ctx.input(|it| it.time);
        let time = notice.time.map_or(f64::INFINITY, |it| it.as_secs_f64());
        let card = Card {
            arrived: Instant::now(),
            shown: Shown::Until(now + time),
            swiped: 0.0,
            closed: false,
            seen: false,
            notice,
        };
        let id = card.notice.id;
        let old = self.cards.iter().position(|it| it.notice.id == id);
        if let Some(index) = old.filter(|index| self.cards[*index].stays()) {
            self.cards[index] = card;
        } else {
            if let Some(index) = old {
                self.cards.remove(index);
            }
            ctx.animate_bool_with_time(area(id), false, 0.0);
            self.cards.insert(0, card);
        }
        let shown = self.cards.iter().enumerate().filter(|(_, it)| it.stays());
        let shown: Vec<_> = shown
            .map(|(index, it)| (index, it.notice.critical))
            .collect();
        if shown.len() > AT_ONCE {
            // The oldest one makes room, critical ones last.
            let oldest = shown.iter().rev().find(|(_, critical)| !critical);
            let (index, _) = *oldest.unwrap_or(&shown[AT_ONCE]);
            self.cards[index].shown = Shown::Leaving;
        }
        for card in self.cards.drain(KEPT.min(self.cards.len())..) {
            self.bus.closed(card.notice.id, Reason::Expired);
        }
    }

    fn close(&mut self, id: u32, reason: Reason) {
        let card = self
            .cards
            .iter_mut()
            .find(|it| it.notice.id == id && !it.closed);
        if let Some(card) = card {
            card.closed = true;
            if card.shown != Shown::No {
                card.shown = Shown::Leaving;
            }
            self.bus.closed(id, reason);
        }
    }

    fn react(&mut self, id: u32, reaction: Reaction) {
        let action = match reaction {
            Reaction::Close => None,
            Reaction::Click => {
                let card = self.cards.iter().find(|it| it.notice.id == id);
                let actions = card.map_or(&[][..], |it| &it.notice.actions);
                let default = actions.iter().find(|(name, _)| name == DEFAULT);
                default.map(|_| DEFAULT.into())
            }
            Reaction::Act(name) => Some(name),
        };
        if let Some(action) = action {
            self.bus.act(id, &action);
        }
        self.close(id, Reason::Dismissed);
    }

    pub fn show(&mut self, ctx: &Context, server: &Server, shared: &mut Shared) {
        for request in self.bus.requests.try_iter().collect::<Vec<_>>() {
            match request {
                Request::Notify(notice) => self.add(ctx, notice),
                Request::Withdraw(id) => self.close(id, Reason::Withdrawn),
                Request::Open(app) => shared.actions.push(Action::Open(app)),
            }
        }

        let screen = server.screen.rect();
        let width = WIDTH.min(screen.width() - 2.0 * GAP);
        // On a phone they fill the top, elsewhere they keep to the corner. The buttons of a
        // maximized window stay free.
        let narrow = screen.width() < 600.0;
        let left = if narrow {
            screen.center().x - width / 2.0
        } else {
            screen.right() - width - GAP
        };
        let mut top = server.work_area().top() + GAP;
        let now = ctx.input(|it| it.time);
        // Ends before the next card.
        let shadow = Shadow {
            offset: [0, 3],
            blur: 12,
            ..theme::SHADOW
        };
        let mut reactions = Vec::new();
        for card in self.cards.iter_mut().filter(|it| it.shown != Shown::No) {
            let id = area(card.notice.id);
            let stays = card.stays();
            let part = ctx.animate_bool_with_time_and_easing(id, stays, 0.16, easing::cubic_out);
            if !stays && part == 0.0 {
                card.shown = Shown::No;
                continue;
            }
            let time = if card.swiped == 0.0 { 0.12 } else { 0.0 };
            let swiped = ctx.animate_value_with_time(id.with("swiped"), card.swiped, time);
            let mut at = pos2(left + swiped, top);
            let away = (1.0 - part) * 40.0;
            if swiped != 0.0 {
                at.x += away * swiped.signum();
            } else if narrow {
                at.y -= away;
            } else {
                at.x += away;
            }

            let shown = Area::new(id)
                .order(Order::Foreground)
                .fixed_pos(at)
                .constrain(false)
                .fade_in(false)
                .sense(Sense::click_and_drag())
                .show(ctx, |ui| {
                    ui.multiply_opacity(part);
                    let palette = theme::palette(ui.visuals());
                    Frame::new()
                        .fill(palette.paper)
                        .stroke(Stroke::new(1.0, palette.line))
                        .corner_radius(theme::CORNER)
                        .shadow(shadow)
                        .show(ui, |ui| content(ui, width, &card.notice, None, shared))
                        .inner
                });
            top += (shown.response.rect.height() + GAP) * part;

            let response = shown.response;
            if let Some(reaction) = shown.inner {
                reactions.push((card.notice.id, reaction));
            } else if response.clicked() {
                reactions.push((card.notice.id, Reaction::Click));
            } else if response.dragged() {
                card.swiped += response.drag_delta().x;
            } else if response.drag_stopped() {
                if card.swiped.abs() > SWIPE {
                    reactions.push((card.notice.id, Reaction::Close));
                } else {
                    card.swiped = 0.0;
                }
            }

            if let Shown::Until(end) = &mut card.shown {
                if response.contains_pointer() || response.dragged() {
                    // Not while the user reads it.
                    *end = end.max(now + 2.0);
                }
                if *end <= now {
                    card.shown = Shown::Leaving;
                    ctx.request_repaint();
                } else if end.is_finite() {
                    ctx.request_repaint_after(Duration::from_secs_f64(*end - now));
                }
            }
        }
        for (id, reaction) in reactions {
            self.react(id, reaction);
        }

        for card in &mut self.cards {
            if card.shown == Shown::No && card.notice.transient && !card.closed {
                self.bus.closed(card.notice.id, Reason::Expired);
                card.closed = true;
            }
        }
        self.cards.retain(|it| it.shown != Shown::No || !it.closed);
    }

    /// Those that are left, for the status panel. Nothing if there are none.
    pub fn list(&mut self, ui: &mut Ui, shared: &Shared) {
        if self.cards.iter().all(|it| it.closed) {
            return;
        }
        let mut reactions = Vec::new();
        ui.horizontal(|ui| {
            ui.heading("Notifications");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Clear").clicked() {
                    let all = self.cards.iter().map(|it| (it.notice.id, Reaction::Close));
                    reactions.extend(all);
                }
            });
        });
        for card in self.cards.iter_mut().filter(|it| !it.closed) {
            card.seen = true;
            if card.shown != Shown::No {
                card.shown = Shown::Leaving;
            }
            let id = card.notice.id;
            let width = ui.available_width();
            let builder = UiBuilder::new().id_salt(id).sense(Sense::click());
            let shown = ui.scope_builder(builder, |ui| {
                Frame::new()
                    .fill(theme::palette(ui.visuals()).soft)
                    .corner_radius(theme::SMALL_CORNER)
                    .show(ui, |ui| {
                        content(ui, width, &card.notice, Some(card.arrived), shared)
                    })
                    .inner
            });
            let click = shown.response.clicked().then_some(Reaction::Click);
            reactions.extend(shown.inner.or(click).map(|it| (id, it)));
        }
        for (id, reaction) in reactions {
            self.react(id, reaction);
        }
    }
}

fn area(notice: u32) -> Id {
    Id::unique(("notice", notice))
}

/// The same above the windows as in the status panel, which also tells who sent it and when.
fn content(
    ui: &mut Ui,
    width: f32,
    notice: &Notice,
    arrived: Option<Instant>,
    shared: &Shared,
) -> Option<Reaction> {
    let palette = theme::palette(ui.visuals());
    let mut reaction = None;
    let corner = ui.cursor().min;
    ui.set_width(width);
    Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let (rect, _) = ui.allocate_exact_size(vec2(ICON, ICON), Sense::hover());
            icon(ui, rect, notice, shared);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let width = ui.available_width() - 24.0;
                let sender = arrived.map(|it| format!("{} · {}", notice.app, age(it)));
                let small = theme::small_font();
                let bold = theme::bold_font();
                let normal = theme::font();
                let lines: Vec<_> = [
                    (sender.unwrap_or_default(), small, palette.muted, 1),
                    (notice.title.clone(), bold, palette.text, 2),
                    (notice.body.clone(), normal, palette.text, 3),
                ]
                .into_iter()
                .filter(|(text, ..)| !text.is_empty())
                .map(|(text, font, color, rows)| {
                    let mut job = LayoutJob::simple(text, font, color, width);
                    job.wrap.max_rows = rows;
                    ui.painter().layout_job(job)
                })
                .collect();
                let height: f32 = lines.iter().map(|it| it.size().y + 2.0).sum();
                ui.add_space(((ICON - height) / 2.0).max(0.0));
                for line in lines {
                    ui.add(Label::new(line));
                }

                let buttons = notice.actions.iter().filter(|(name, _)| name != DEFAULT);
                if buttons.clone().next().is_some() {
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                        for (name, label) in buttons {
                            if ui.button(label).clicked() {
                                reaction = Some(Reaction::Act(name.clone()));
                            }
                        }
                    });
                }
            });
        });
    });
    let close = Rect::from_min_size(
        pos2(corner.x + width - 38.0, corner.y + 2.0),
        vec2(36.0, 36.0),
    );
    let mut ui = ui.new_child(UiBuilder::new().max_rect(close));
    ui.visuals_mut().override_text_color = Some(palette.muted);
    if widgets::icon_button(&mut ui, "close", "Dismiss").clicked() {
        reaction = Some(Reaction::Close);
    }
    reaction
}

/// The picture of a notification, or that of its app.
fn icon(ui: &Ui, rect: Rect, notice: &Notice, shared: &Shared) {
    if let Some(picture) = &notice.picture {
        let size = picture.resolution_vec2();
        let rect = Rect::from_center_size(rect.center(), size * (ICON / size.max_elem()));
        return Image::new(picture)
            .corner_radius(theme::SMALL_CORNER)
            .paint_at(ui, rect);
    }
    let app = shared
        .entries
        .of_window(notice.entry.as_ref().unwrap_or(&notice.app));
    let icons = notice.icons.iter().chain(app.map(|it| &it.icon));
    let icons: Vec<_> = icons.map(String::as_str).collect();
    let name = app.map_or(&notice.app, |it| &it.name);
    pictures::paint(ui.painter(), &icons, name, rect);
}

fn age(since: Instant) -> String {
    match since.elapsed().as_secs() / 60 {
        0 => "now".into(),
        minutes @ 1..60 => format!("{minutes} min"),
        minutes @ 60..1440 => format!("{} h", minutes / 60),
        minutes => format!("{} d", minutes / 1440),
    }
}
