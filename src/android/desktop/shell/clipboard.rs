//! What was copied lately, to paste it into the window in front.

use std::{
    collections::HashMap,
    io::Cursor,
    sync::{Arc, OnceLock},
    thread,
};

use egui::{
    pos2, text::LayoutJob, text_edit::TextEditState, vec2, Align, Align2, Button, Context, Frame,
    Id, Image, Key, LayerId, Layout, Modifiers, Popup, PopupCloseBehavior, Rect, RectAlign,
    ScrollArea, Sense, TextureHandle, TextureOptions, Ui,
};
use image::ImageReader;

use super::{icons, theme, widgets, Action, Shell};
use crate::android::desktop::{
    history::{Entry, History},
    pictures,
    server::{Selection, Server, URI_LIST},
    windows::{Content, WindowId},
};

const WIDTH: f32 = 380.0;
/// Of the rows.
const HEIGHT: f32 = 6.5 * ROW;
const ROW: f32 = 54.0;
const PICTURE: f32 = 40.0;
const BUTTON: f32 = 36.0;
const MARGIN: f32 = 8.0;
/// As much of a text as could fit in its row.
const START: usize = 200;

pub struct Panel {
    /// The text cursor or the pointer, and where the panel is from there.
    anchor: (Rect, RectAlign),
    /// How many there were when it opened. It stays as tall, so that nothing moves.
    count: usize,
    query: String,
    /// What the keys are about.
    selected: usize,
    /// It has to come into view.
    scrolls: bool,
    /// It was just opened.
    fresh: bool,
    /// The search field gets the keys right away.
    types: bool,
    /// The window in front.
    window: Option<WindowId>,
    /// What had the keys in it, if it is ours, and gets them back with the text selected in there.
    before: Option<(Id, Option<TextEditState>)>,
    /// Once they are drawn.
    pictures: HashMap<u64, Arc<OnceLock<Option<TextureHandle>>>>,
}

enum Command {
    Paste(Entry),
    Pin(u64),
    Remove(u64),
    Clear,
}

fn id() -> Id {
    Id::unique("clipboard")
}

fn search() -> Id {
    Id::unique("clipboard search")
}

/// It has the keys for now, and then the field that had them before gets them back.
pub fn is_open(ctx: &Context) -> bool {
    Popup::is_id_open(ctx, id())
}

impl Shell {
    /// Show what was copied, or leave that.
    pub fn toggle_clipboard(&mut self, server: &mut Server, by_key: bool) {
        if is_open(&self.ctx) {
            return Popup::close_id(&self.ctx, id());
        }
        let window = server.focused_window();
        let cursor = match window.map(|it| &it.content) {
            Some(Content::App(_)) => self.output.ime.map(|it| it.cursor_rect),
            // There is room for a finger around that.
            _ => server
                .text_field()
                .map(|it| Rect::from_min_max(it.area.center_top(), it.area.center_bottom())),
        };
        let screen = match window.filter(|_| cursor.is_some()) {
            Some(window) => server.screen(window.screen),
            None => server.pointer_screen(),
        };
        self.menus_on = screen.id;
        let pointer = Rect::from_pos(server.seat.pointer);
        let middle = RectAlign {
            parent: Align2::CENTER_CENTER,
            child: Align2::CENTER_CENTER,
        };
        let focused = self.ctx.memory(|it| it.focused());
        self.clipboard = Some(Panel {
            anchor: match cursor.or(self.has_mouse.then_some(pointer)) {
                Some(anchor) => (anchor, RectAlign::BOTTOM_START),
                None => (server.in_sight(screen), middle),
            },
            count: self.shared.history.find("").count(),
            query: String::new(),
            selected: 0,
            scrolls: false,
            fresh: true,
            // A finger would bring up Android's keyboard with it.
            types: by_key || self.has_mouse,
            window: server.focus,
            before: focused.map(|it| (it, TextEditState::load(&self.ctx, it))),
            pictures: HashMap::new(),
        });
        server.close_popups(None);
        self.launcher.open = false;
        self.switcher.open = false;
        Popup::open_id(&self.ctx, id());
        server.stale_layout = true;
    }

    pub(super) fn show_clipboard(&mut self, ctx: &Context, server: &mut Server) {
        let Some(panel) = &mut self.clipboard else {
            return;
        };
        let shared = &mut self.shared;
        let mut found: Vec<_> = shared.history.find(&panel.query).cloned().collect();
        let theirs = shared.copied.as_ref().filter(|_| panel.query.is_empty());
        let theirs = theirs.filter(|it| matches!(it, Selection::Android(clip) if !clip.secret));
        if let Some(theirs) = theirs {
            // Android tells more only if it is pasted.
            let words = match (theirs.has(URI_LIST), theirs.has("text/plain")) {
                (true, true) => "Files from Android",
                (true, false) => "Picture from Android",
                _ => "Text from Android",
            };
            let entry = Entry {
                id: 0,
                content: Arc::default(),
                pinned: false,
                words: words.into(),
            };
            found.insert(0, entry);
        }
        let mut asked = panel.keys(ctx, &found);
        let (anchor, align) = panel.anchor;
        let room = server.screen(self.menus_on).size().x - 2.0 * (theme::GAP + MARGIN);
        Popup::new(id(), ctx.clone(), anchor, LayerId::background())
            .open_memory(None)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .align(align)
            .gap(theme::GAP)
            .frame(Frame::window(&ctx.global_style()).inner_margin(MARGIN))
            .show(|ui| {
                ui.set_width(WIDTH.min(room));
                let clicked = panel.content(ui, &shared.history, &found);
                asked = asked.take().or(clicked);
            });
        let mut gone = Vec::new();
        match asked {
            Some(Command::Paste(entry)) => {
                Popup::close_id(ctx, id());
                if entry.id != 0 {
                    let what = Some(Selection::Ours(entry.content));
                    shared.actions.push(Action::Copy(what));
                }
                let in_terminal = server.focused_window().is_some_and(|it| {
                    let entry = shared.entries.of_window(&it.app_id);
                    it.app_id == "terminal" || entry.is_some_and(|it| it.is_terminal)
                });
                let keys = match in_terminal {
                    true => "Ctrl+Shift+V",
                    false => "Ctrl+V",
                };
                shared.actions.push(Action::Press(keys.into()));
            }
            Some(Command::Pin(id)) => {
                shared.history.toggle_pin(id);
                ctx.request_repaint();
            }
            Some(Command::Remove(id)) => gone = shared.history.remove(|it| it.id == id),
            Some(Command::Clear) => gone = shared.history.remove(|it| !it.pinned),
            None => {}
        }
        if !gone.is_empty() {
            // It can't be pasted anymore either.
            if server.copied().is_some_and(|it| gone.contains(it)) {
                server.select(None);
            }
            ctx.request_repaint();
        }
        if !is_open(ctx) {
            let focused = ctx.memory(|it| it.focused());
            let is_free = panel.window == server.focus && focused.is_none_or(|it| it == search());
            if let Some((widget, text)) = panel.before.take().filter(|_| is_free) {
                ctx.memory_mut(|it| it.request_focus(widget));
                if let Some(text) = text {
                    text.store(ctx, widget);
                }
            }
            self.clipboard = None;
        }
    }
}

impl Panel {
    fn keys(&mut self, ctx: &Context, found: &[Entry]) -> Option<Command> {
        let pressed = |modifiers, key| ctx.input_mut(|it| it.consume_key(modifiers, key));
        for (key, by) in [(Key::ArrowUp, -1), (Key::ArrowDown, 1)] {
            if pressed(Modifiers::NONE, key) {
                self.selected = self.selected.saturating_add_signed(by);
                self.scrolls = true;
            }
        }
        self.selected = self.selected.min(found.len().saturating_sub(1));
        // Also if nothing is found, or Enter would take the keys from the search field.
        let command: fn(&Entry) -> Command = if pressed(Modifiers::NONE, Key::Enter) {
            |it| Command::Paste(it.clone())
        } else if pressed(Modifiers::NONE, Key::Delete) {
            |it| Command::Remove(it.id)
        } else if pressed(Modifiers::COMMAND, Key::P) {
            |it| Command::Pin(it.id)
        } else {
            return None;
        };
        found.get(self.selected).map(command)
    }

    fn content(&mut self, ui: &mut Ui, history: &History, found: &[Entry]) -> Option<Command> {
        let mut asked = None;
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.heading("Clipboard");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let clears = history.find("").any(|it| !it.pinned);
                if ui.add_enabled(clears, Button::new("Clear")).clicked() {
                    asked = Some(Command::Clear);
                }
            });
        });
        let fresh = !ui.is_sizing_pass() && std::mem::take(&mut self.fresh);
        if fresh && self.types {
            ui.memory_mut(|it| it.request_focus(search()));
        }
        let width = ui.available_width();
        if widgets::search_field(ui, search(), &mut self.query, width).changed() {
            self.selected = 0;
            self.scrolls = true;
            ui.ctx().request_repaint();
        }
        self.count = self.count.max(found.len()).max(1);
        let room = ui.ctx().content_rect().height() - 2.0 * ROW - 4.0 * MARGIN;
        let height = (self.count as f32 * ROW).min(HEIGHT).min(room.max(ROW));
        let rows = ScrollArea::vertical().auto_shrink(false);
        let mut rows = rows.max_height(height).min_scrolled_height(height);
        if fresh {
            rows = rows.vertical_scroll_offset(0.0);
        }
        rows.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if found.is_empty() {
                let words = match self.query.is_empty() {
                    true => "Nothing copied yet",
                    false => "Nothing found",
                };
                let (rect, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
                let color = theme::palette(ui.visuals()).muted;
                let align = Align2::CENTER_CENTER;
                widgets::text(ui, rect, align, words, theme::font(), color);
                return;
            }
            for (index, entry) in found.iter().enumerate() {
                let clicked = ui.push_id(entry.id, |ui| self.row(ui, index, entry)).inner;
                asked = asked.take().or(clicked);
            }
        });
        asked
    }

    fn row(&mut self, ui: &mut Ui, index: usize, entry: &Entry) -> Option<Command> {
        let size = vec2(ui.available_width(), ROW);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let selected = index == self.selected;
        if selected && std::mem::take(&mut self.scrolls) {
            ui.scroll_to_rect(rect, None);
        }
        if !ui.is_rect_visible(rect) {
            return None;
        }
        let palette = theme::palette(ui.visuals());
        let ground = rect.shrink2(vec2(0.0, 1.0));
        widgets::ground(ui, &response, ground, palette.text, selected);

        let mut room = rect.shrink2(vec2(MARGIN, 0.0));
        let symbol = match &entry.content {
            _ if entry.id == 0 => "phone",
            it if it.picture.is_some() => "picture",
            it if !it.files.is_empty() => "file",
            _ => "",
        };
        if !symbol.is_empty() {
            let center = room.left_center() + vec2(PICTURE / 2.0, 0.0);
            match self.picture(ui, entry) {
                Some(picture) => {
                    let size = picture.resolution_vec2();
                    let size = size * (PICTURE / size.max_elem());
                    let place = Rect::from_center_size(center, size);
                    Image::new(&picture).corner_radius(3).paint_at(ui, place);
                }
                None => icons::paint(ui, symbol, center, 20.0, palette.muted),
            }
            room.min.x += PICTURE + MARGIN;
        }

        let mut asked = response.clicked().then(|| Command::Paste(entry.clone()));
        if entry.id != 0 {
            let pin = match entry.pinned {
                true => ("pinned", "Unpin", palette.link, Command::Pin(entry.id)),
                false => ("pin", "Pin", palette.muted, Command::Pin(entry.id)),
            };
            let remove = ("trash", "Remove", palette.muted, Command::Remove(entry.id));
            for (symbol, hint, color, command) in [remove, pin] {
                let place = Rect::from_min_max(pos2(room.right() - BUTTON, room.top()), room.max);
                let button = ui.put(place, |ui: &mut Ui| {
                    ui.visuals_mut().override_text_color = Some(color);
                    widgets::icon_button(ui, symbol, hint)
                });
                if button.clicked() {
                    asked = Some(command);
                }
                room.max.x -= BUTTON;
            }
        }

        let words: String = match &*entry.words {
            "" => "Picture".into(),
            words => words.chars().take(START).collect(),
        };
        let mut words = LayoutJob::simple(words, theme::font(), palette.text, room.width());
        words.wrap.max_rows = 2;
        let words = ui.painter().layout_job(words);
        let at = Align2::LEFT_CENTER.align_size_within_rect(words.size(), room);
        ui.painter().galley(at.min, words, palette.text);
        asked
    }

    /// Small, and drawn on another thread.
    fn picture(&mut self, ui: &Ui, entry: &Entry) -> Option<TextureHandle> {
        let data = &entry.content.picture.as_ref()?.data;
        let texture = self.pictures.entry(entry.id).or_insert_with(|| {
            let texture = Arc::<OnceLock<_>>::default();
            let (drawn, data, ctx) = (texture.clone(), data.clone(), ui.ctx().clone());
            let pixels = (PICTURE * ctx.pixels_per_point()).round() as u32;
            thread::spawn(move || {
                let reader = ImageReader::new(Cursor::new(data)).with_guessed_format();
                let image = reader.ok().and_then(|it| pictures::decode(it, pixels));
                let load = |it| ctx.load_texture("copied", it, TextureOptions::LINEAR);
                let _ = drawn.set(image.map(load));
                ctx.request_repaint();
            });
            texture
        });
        texture.get().cloned().flatten()
    }
}
