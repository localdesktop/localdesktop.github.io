//! Finds text in what a terminal shows and in what scrolled away.

use alacritty_terminal::{
    grid::Dimensions,
    index::{Boundary, Column, Direction, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::search::{Match, RegexIter, RegexSearch},
    Term,
};
use egui::{
    output::IMEOutput, pos2, vec2, Align, Frame, IMEPurpose, Id, Key, Label, Layout, Modifiers,
    Rect, RichText, Ui, UiBuilder,
};

use super::{
    pty::Listener,
    view::{size_of, View},
    ALL_KEYS,
};
use crate::android::desktop::shell::{
    bar, theme,
    widgets::{icon_button, search_field},
};

const WIDTH: f32 = 380.0;
const HEIGHT: f32 = 44.0;
/// How many lines are behind the field.
const COVERED: i32 = 3;
/// To count the matches in more lines takes too long.
const COUNTED: usize = 2000;
/// How many rows beyond those in view a match can reach. A line can have thousands.
const BEYOND: usize = 100;

#[derive(Default)]
pub struct Search {
    words: String,
    regex: Option<RegexSearch>,
    /// Which match is chosen, for the user.
    result: String,
    pub rect: Option<Rect>,
    /// The field still has to get the focus.
    pub fresh: bool,
}

#[derive(Clone, Copy)]
enum Step {
    Up,
    Down,
    /// The words changed.
    Stay,
}

impl Search {
    /// From the top to the bottom.
    pub fn matches(&mut self, term: &Term<Listener>, first: Line, last: Line) -> Vec<Match> {
        let Some(regex) = &mut self.regex else {
            return Vec::new();
        };
        let start = term.line_search_left(Point::new(first, Column(0)));
        let start = start.max(Point::new(first - BEYOND, Column(0)));
        let end = term.line_search_right(Point::new(last, Column(0)));
        let end = end.min(Point::new(last + BEYOND, term.last_column()));
        RegexIter::new(start, end, Direction::Right, term, regex).collect()
    }

    fn compile(&mut self) {
        let mut regex = String::new();
        for char in self.words.chars() {
            if r"\.+*?()|[]{}^$#&-~".contains(char) {
                regex.push('\\');
            }
            regex.push(char);
        }
        // It ignores case unless there are capitals.
        let found = RegexSearch::new(&regex).ok();
        self.regex = found.filter(|_| !regex.is_empty());
    }
}

impl View {
    /// The field and its buttons, over the upper right corner.
    pub fn search_bar(&mut self, ui: &mut Ui, id: Id, gets_keys: bool) {
        let Some(search) = &mut self.search else {
            return;
        };
        let width = (self.rect.width() - 2.0 * theme::GAP).min(WIDTH);
        // The upper end of the window can be out of sight, because of Android's keyboard.
        let lowest = self.rect.bottom() - theme::GAP - HEIGHT;
        let top = self.rect.top().max(bar::HEIGHT) + theme::GAP;
        let corner = pos2(self.rect.right() - theme::GAP - width, top.min(lowest));
        let rect = Rect::from_min_size(corner, vec2(width, HEIGHT));
        search.rect = Some(rect);
        let frame = Frame::menu(ui.style()).inner_margin(0);
        ui.painter().add(frame.paint(rect));
        let builder = UiBuilder::new().id_salt(id).max_rect(rect.shrink(6.0));
        let layout = Layout::right_to_left(Align::Center);
        let mut ui = ui.new_child(builder.layout(layout));
        ui.shrink_clip_rect(rect);
        ui.spacing_mut().item_spacing.x = 2.0;

        if std::mem::take(&mut search.fresh) {
            ui.memory_mut(|it| it.request_focus(id));
        }
        let focused = ui.memory(|it| it.has_focus(id));
        // Before the field, which would let go of the focus.
        let pressed = |held, key| focused && ui.input_mut(|it| it.consume_key(held, key));
        let mut done = pressed(Modifiers::NONE, Key::Escape);
        let mut step = None;
        if pressed(Modifiers::SHIFT, Key::Enter) {
            step = Some(Step::Down);
        } else if pressed(Modifiers::NONE, Key::Enter) {
            step = Some(Step::Up);
        }

        done |= icon_button(&mut ui, "close", "Close").clicked();
        if icon_button(&mut ui, "down", "Next").clicked() {
            step = Some(Step::Down);
        }
        if icon_button(&mut ui, "chevron up", "Previous").clicked() {
            step = Some(Step::Up);
        }
        if !search.result.is_empty() && width > 300.0 {
            ui.add_space(4.0);
            let color = theme::palette(ui.visuals()).muted;
            let text = RichText::new(&search.result).font(theme::small_font());
            ui.add(Label::new(text.color(color)));
            ui.add_space(4.0);
        }
        let width = ui.available_width();
        let field = search_field(&mut ui, id, &mut search.words, width);
        // A click on a button leaves it the focus.
        let click = ui.input(|it| it.pointer.interact_pos().filter(|_| it.pointer.any_click()));
        if click.is_some_and(|it| rect.contains(it)) {
            field.request_focus();
        }
        // Or egui would take the focus away before we see Escape.
        ui.memory_mut(|it| it.set_focus_lock_filter(id, ALL_KEYS));
        if field.changed() {
            search.compile();
            step = Some(Step::Stay);
        }
        if field.gained_focus() {
            self.used = ui.input(|it| it.time);
        } else if focused && !gets_keys {
            field.surrender_focus();
        }
        if done {
            field.surrender_focus();
            self.search = None;
            ui.ctx().request_repaint();
        } else if let Some(step) = step {
            self.find(&ui, step);
        }
        if field.has_focus() {
            // The windows move up until the match is in sight too, below this.
            let mut shown = self.cursor_rect();
            shown.min.y = (shown.min.y - HEIGHT - 2.0 * theme::GAP).max(self.rect.top());
            ui.output_mut(|it| {
                it.ime = Some(IMEOutput {
                    purpose: IMEPurpose::Normal,
                    rect: field.rect,
                    cursor_rect: shown,
                    should_interrupt_composition: false,
                });
            });
        }
    }

    /// Select another match, and bring it into sight.
    fn find(&mut self, ui: &Ui, step: Step) {
        ui.ctx().request_repaint();
        let Some(search) = &mut self.search else {
            return;
        };
        let mut term = self.pty.term.lock();
        let selected = term.selection.take().and_then(|it| it.to_range(&term));
        let now = selected.map_or_else(
            || {
                let shown = term.bottommost_line() - term.grid().display_offset();
                Point::new(shown, term.last_column())
            },
            |it| it.start,
        );
        let (from, way) = match step {
            Step::Up => (now.sub(&*term, Boundary::None, 1), Direction::Left),
            Step::Down => (now.add(&*term, Boundary::None, 1), Direction::Right),
            Step::Stay => (now, Direction::Left),
        };
        search.result.clear();
        let Some(regex) = &mut search.regex else {
            return;
        };
        let Some(chosen) = term.search_next(regex, from, way, Side::Left, None) else {
            search.result = "Not found".into();
            return;
        };
        let (start, end) = chosen.into_inner();
        if term.total_lines() < COUNTED {
            let all = search.matches(&term, term.topmost_line(), term.bottommost_line());
            let index = all.partition_point(|it| *it.start() <= start);
            search.result = format!("{index} of {}", all.len());
        }
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        term.selection = Some(selection);

        let row = start.line.0 + term.grid().display_offset() as i32;
        drop(term);
        // Android's keyboard can be over the lower part.
        let bottom = ui.ctx().content_rect().bottom().min(self.rect.bottom());
        let rows = size_of(self.rect.with_max_y(bottom), &self.cells).1 as i32;
        if !(COVERED..rows).contains(&row) {
            self.scroll_to((rows / 2 - start.line.0) as f32 * self.cells.size.y);
        }
    }
}
