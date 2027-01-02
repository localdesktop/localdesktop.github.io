//! One shell on the screen, and what the pointer does to it.

use std::{
    ops::RangeInclusive,
    os::fd::{AsRawFd, RawFd},
};

use alacritty_terminal::{
    grid::{Dimensions, Scroll},
    index::{Column, Direction, Line, Point},
    selection::{Selection, SelectionType},
    term::{test::TermSize, TermMode},
    Term,
};
use egui::{
    pos2, vec2, CursorIcon, Event, Key, Modifiers, OutputCommand, PointerButton, Pos2, Rect, Ui,
    Vec2,
};

use super::{
    keys,
    paint::{Cells, Marks},
    pty::{End, Listener, Pty},
    search::Search,
};
use crate::android::desktop::shell::theme;

/// Around the cells. The scrollbar is on the right one.
const MARGIN: Vec2 = vec2(10.0, 6.0);
const SCROLLBAR: f32 = 4.0;
/// Seconds until a finger that stays put selects, and those between the clicks of a double click.
const LONG_PRESS: f64 = 0.5;
const DOUBLE_CLICK: f64 = 0.35;
/// How far a finger moves before it scrolls.
const SLOP: f32 = 8.0;
/// Seconds that the bell lights up the terminal.
const BELL: f64 = 0.15;

/// What the pointer holds.
#[derive(Clone, Copy, PartialEq)]
enum Hold {
    /// A finger that may still tap, scroll or select.
    Finger {
        at: Pos2,
        since: f64,
    },
    Scroll,
    Select {
        finger: bool,
    },
    Scrollbar,
    /// The app gets it.
    Button(u8, Point),
}

pub struct View {
    pub pty: Pty,
    /// When it got the keys last.
    pub used: f64,
    pub search: Option<Search>,
    /// Of the cells, and one that waits until the window stops changing.
    size: (usize, usize),
    next_size: (usize, usize),
    pub rect: Rect,
    pub cells: Cells,
    hold: Option<Hold>,
    /// How far the content is moved down, by less than a line.
    shift: f32,
    /// What is left of scrolling an app by whole lines.
    unscrolled: f32,
    /// How fast it still scrolls after the finger let go.
    speed: f32,
    /// The last click, and how many there were in a row.
    click: (f64, Point, usize),
    focused: bool,
    bell: Option<f64>,
}

/// What the pointer asks the window for.
pub enum Wish {
    Menu(Pos2),
    Open(String),
}

pub fn size_of(rect: Rect, cells: &Cells) -> (usize, usize) {
    let size = ((rect.size() - 2.0 * MARGIN) / cells.size + Vec2::splat(0.01)).floor();
    (size.x.max(2.0) as usize, size.y.max(1.0) as usize)
}

impl View {
    pub fn start(
        ui: &Ui,
        rect: Rect,
        cells: Cells,
        command: Option<&str>,
        beside: Option<&View>,
    ) -> std::io::Result<Self> {
        // Such as those that the shell's setup brought.
        theme::find_new_fonts(ui.ctx());
        let size = size_of(rect, &cells);
        Ok(Self {
            pty: Pty::start(
                ui.ctx(),
                command,
                beside.and_then(|it| it.pty.folder()),
                TermSize::new(size.0, size.1),
            )?,
            used: ui.input(|it| it.time),
            search: None,
            size,
            next_size: size,
            rect,
            cells,
            hold: None,
            shift: 0.0,
            unscrolled: 0.0,
            speed: 0.0,
            click: (0.0, Point::default(), 0),
            focused: false,
            bell: None,
        })
    }

    /// Another one for each that is open.
    pub fn id(&self) -> RawFd {
        self.pty.master.as_raw_fd()
    }

    pub fn title(&self) -> String {
        let title = self.pty.title();
        title.unwrap_or_else(|| "Terminal".into())
    }

    pub fn end(&self) -> Option<End> {
        self.pty.end()
    }

    pub fn send(&mut self, input: &[u8]) {
        if input.is_empty() {
            return;
        }
        self.pty.send(input);
        let mut term = self.pty.term.lock();
        term.selection = None;
        term.scroll_display(Scroll::Bottom);
        self.shift = 0.0;
        self.speed = 0.0;
    }

    pub fn paste(&mut self, text: &str) {
        let mode = *self.pty.term.lock().mode();
        self.send(&keys::paste(text, mode));
    }

    /// A key that isn't one of the window's shortcuts. `sticky` is Ctrl or Alt of the extra keys.
    pub fn key(&mut self, key: Key, held: Modifiers, sticky: &mut Modifiers) {
        let mut term = self.pty.term.lock();
        let mode = *term.mode();
        if held == Modifiers::SHIFT && !mode.contains(TermMode::ALT_SCREEN) {
            let scroll = match key {
                Key::PageUp => Some(Scroll::PageUp),
                Key::PageDown => Some(Scroll::PageDown),
                Key::Home => Some(Scroll::Top),
                Key::End => Some(Scroll::Bottom),
                _ => None,
            };
            if let Some(scroll) = scroll {
                self.shift = 0.0;
                return term.scroll_display(scroll);
            }
        }
        drop(term);
        // One that types text is still to come as that.
        if keys::key(key, held, mode).is_some() {
            let held = held | std::mem::take(sticky);
            self.send(&keys::key(key, held, mode).unwrap_or_default());
        }
    }

    /// Of the text cursor, or of what the search chose.
    pub fn cursor_rect(&self) -> Rect {
        let term = self.pty.term.lock();
        let chosen = self.search.as_ref().and(term.selection.as_ref());
        let chosen = chosen.and_then(|it| it.to_range(&term));
        let Point { line, column } = chosen.map_or(term.grid().cursor.point, |it| it.start);
        let row = line.0 + term.grid().display_offset() as i32;
        let at = vec2(column.0 as f32, row as f32) * self.cells.size;
        Rect::from_min_size(self.corner() + at, self.cells.size)
    }

    pub fn selected(&self) -> Option<String> {
        let text = self.pty.term.lock().selection_to_string();
        text.filter(|it| !it.is_empty())
    }

    /// Forget what scrolled away, and let the shell draw its prompt at the top.
    pub fn clear(&mut self) {
        self.send(b"\x0c");
        self.pty.term.lock().grid_mut().clear_history();
    }

    /// The pointer can be `free`, or drag something else.
    pub fn ui(&mut self, ui: &Ui, cells: Cells, focused: bool, free: bool) -> Option<Wish> {
        let rect = self.rect;
        self.cells = cells;
        let now = ui.input(|it| it.time);
        self.resize(ui);

        let news = {
            let mut news = self.pty.see_news();
            (std::mem::take(&mut news.bell), news.copied.take())
        };
        if news.0 {
            self.bell = Some(now);
        }
        if let Some(text) = news.1 {
            ui.ctx().copy_text(text);
        }
        if std::mem::replace(&mut self.focused, focused) != focused {
            let reports = self.pty.term.lock().mode().contains(TermMode::FOCUS_IN_OUT);
            if reports {
                self.pty.send(if focused { b"\x1b[I" } else { b"\x1b[O" });
            }
        }

        // The finger stopped before it lets go.
        if ui.input(|it| it.pointer.time_since_last_movement()) > 0.1 && self.hold.is_some() {
            self.speed = 0.0;
        }
        let mut wish = None;
        let events = ui.input(|it| it.events.clone());
        for event in events {
            match event {
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers,
                } => {
                    if !pressed {
                        let selects = matches!(self.hold, Some(Hold::Select { .. }));
                        wish = self.release(pos, modifiers, now).or(wish);
                        if let Some(text) = self.selected().filter(|_| selects) {
                            let settled = OutputCommand::TextSelectionSettled(text);
                            ui.ctx().send_cmd(settled);
                        }
                    } else if free && self.is_at(ui, pos) {
                        self.used = now;
                        let finger = ui.input(|it| it.any_touches());
                        wish = self.press(pos, button, modifiers, finger, now).or(wish);
                    }
                }
                Event::PointerMoved(pos) => {
                    let held = ui.input(|it| it.modifiers);
                    self.drag(pos, held);
                }
                _ => {}
            }
        }
        self.keep_going(ui, now);

        // The strip on the right belongs to the scrollbar.
        let pointer = ui.input(|it| it.pointer.latest_pos());
        let hovered = free && pointer.is_some_and(|it| self.is_at(ui, it));
        let pointer = pointer.filter(|_| hovered || self.hold.is_some());
        let held = ui.input(|it| it.modifiers);
        if hovered {
            let by = ui.input(|it| it.smooth_scroll_delta().y);
            if by != 0.0 {
                self.speed = 0.0;
                self.scroll(by, pointer.unwrap_or(rect.center()), held);
            }
        }
        let link = pointer.filter(|_| held.ctrl).and_then(|at| self.link(at));
        if pointer.is_some_and(|at| !self.scrollbar().contains(at)) {
            let term = self.pty.term.lock();
            ui.ctx().set_cursor_icon(if link.is_some() {
                CursorIcon::PointingHand
            } else if term.mode().intersects(TermMode::MOUSE_MODE) && !held.shift {
                CursorIcon::Default
            } else {
                CursorIcon::Text
            });
        }

        self.paint(ui, now, pointer, link.map(|(range, _)| range));
        wish
    }

    /// This is on it, and nothing else is above.
    pub fn is_at(&self, ui: &Ui, at: Pos2) -> bool {
        let search = self.search.as_ref().and_then(|it| it.rect);
        let covered = search.is_some_and(|it| it.contains(at));
        self.rect.contains(at) && !covered && ui.ctx().layer_id_at(at) == Some(ui.layer_id())
    }

    /// Where the cells start.
    fn corner(&self) -> Pos2 {
        self.rect.min + MARGIN
    }

    /// The right margin.
    fn scrollbar(&self) -> Rect {
        self.rect
            .with_min_x(self.rect.right() - SCROLLBAR - MARGIN.x)
    }

    /// Fit the cells into the window, once that keeps its size: a shell draws its prompt again
    /// every time.
    fn resize(&mut self, ui: &Ui) {
        let size = size_of(self.rect, &self.cells);
        let stable = std::mem::replace(&mut self.next_size, size) == size;
        if size == self.size {
            return;
        }
        if !stable {
            return ui.ctx().request_repaint();
        }
        self.size = size;
        let size = TermSize::new(size.0, size.1);
        self.pty.resize(&size);
        self.pty.term.lock().resize(size);
    }

    /// The cell at a position, and which half of it.
    fn cell_at(&self, term: &Term<Listener>, at: Pos2) -> (Point, Direction) {
        let at = at - self.corner() - vec2(0.0, self.shift);
        let column = (at.x / self.cells.size.x).max(0.0);
        let row = (at.y / self.cells.size.y).floor() as i32;
        let line = Line(row - term.grid().display_offset() as i32)
            .clamp(term.topmost_line(), term.bottommost_line());
        let side = match column.fract() < 0.5 && column < self.size.0 as f32 {
            true => Direction::Left,
            false => Direction::Right,
        };
        let column = (column as usize).min(self.size.0 - 1);
        (Point::new(line, Column(column)), side)
    }

    fn press(
        &mut self,
        at: Pos2,
        button: PointerButton,
        held: Modifiers,
        finger: bool,
        now: f64,
    ) -> Option<Wish> {
        if self.hold.is_some() {
            return None;
        }
        self.speed = 0.0;
        let primary = button == PointerButton::Primary;
        if primary && self.scrollbar().contains(at) && !finger {
            self.hold = Some(Hold::Scrollbar);
            self.drag(at, held);
            return None;
        }
        if primary && held.ctrl {
            if let Some((_, link)) = self.link(at) {
                return Some(Wish::Open(link));
            }
        }
        if finger {
            self.hold = Some(Hold::Finger { at, since: now });
            return None;
        }
        if self.wants_mouse(held) {
            let button = match button {
                PointerButton::Primary => 0,
                PointerButton::Middle => 1,
                PointerButton::Secondary => 2,
                _ => return None,
            };
            let point = self.report(button, true, at, held);
            self.hold = Some(Hold::Button(button, point));
            return None;
        }
        if button == PointerButton::Secondary {
            return Some(Wish::Menu(at));
        }
        if primary {
            self.select(at, held.shift, now);
            self.hold = Some(Hold::Select { finger: false });
        }
        None
    }

    /// Start to select at a position: a word at the second click, a line at the third.
    fn select(&mut self, at: Pos2, extend: bool, now: f64) {
        let mut term = self.pty.term.lock();
        let (point, side) = self.cell_at(&term, at);
        if let Some(selection) = term.selection.as_mut().filter(|_| extend) {
            return selection.update(point, side);
        }
        let (last, where_, count) = self.click;
        let again = now - last < DOUBLE_CLICK && where_ == point;
        let count = if again { count % 3 + 1 } else { 1 };
        self.click = (now, point, count);
        let kind = match count {
            1 => SelectionType::Simple,
            2 => SelectionType::Semantic,
            _ => SelectionType::Lines,
        };
        term.selection = Some(Selection::new(kind, point, side));
    }

    fn drag(&mut self, at: Pos2, held: Modifiers) {
        match self.hold {
            Some(Hold::Finger { at: from, .. }) if from.distance(at) > SLOP => {
                self.hold = Some(Hold::Scroll);
            }
            Some(Hold::Select { .. }) => {
                let mut term = self.pty.term.lock();
                let (point, side) = self.cell_at(&term, at);
                if let Some(selection) = &mut term.selection {
                    selection.update(point, side);
                }
            }
            Some(Hold::Scrollbar) => {
                let history = self.pty.term.lock().history_size() as f32;
                let rows = self.size.1 as f32;
                let part = (at.y - self.rect.top()) / self.rect.height();
                // The middle of the thumb follows the pointer.
                let offset = history + rows / 2.0 - part * (history + rows);
                self.scroll_to(offset * self.cells.size.y);
            }
            Some(Hold::Button(button, last)) => {
                let mode = *self.pty.term.lock().mode();
                let point = self.cell_at(&self.pty.term.lock(), at).0;
                if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) && point != last {
                    self.report(button + 32, true, at, held);
                    self.hold = Some(Hold::Button(button, point));
                }
            }
            None if self.rect.contains(at) => {
                let motion = self.pty.term.lock().mode().contains(TermMode::MOUSE_MOTION);
                if motion && !held.shift {
                    self.report(35, true, at, held);
                }
            }
            _ => {}
        }
    }

    fn release(&mut self, at: Pos2, held: Modifiers, now: f64) -> Option<Wish> {
        match self.hold.take()? {
            Hold::Finger { .. } => {
                if self.wants_mouse(held) {
                    self.report(0, true, at, held);
                    self.report(0, false, at, held);
                } else {
                    self.select(at, false, now);
                }
                None
            }
            Hold::Select { finger: true } => Some(Wish::Menu(at)),
            Hold::Button(button, _) => {
                self.report(button, false, at, held);
                None
            }
            _ => None,
        }
    }

    /// What happens over time, while the pointer may not even move.
    fn keep_going(&mut self, ui: &Ui, now: f64) {
        let (step, velocity, delta, pointer, held) = ui.input(|it| {
            (
                it.stable_dt.min(0.05),
                it.pointer.velocity().y,
                it.pointer.delta().y,
                it.pointer.latest_pos(),
                it.modifiers,
            )
        });
        match self.hold {
            Some(Hold::Finger { at, since }) => {
                let left = since + LONG_PRESS - now;
                if left <= 0.0 {
                    let mut term = self.pty.term.lock();
                    let (point, side) = self.cell_at(&term, at);
                    let word = Selection::new(SelectionType::Semantic, point, side);
                    term.selection = Some(word);
                    drop(term);
                    self.hold = Some(Hold::Select { finger: true });
                } else {
                    let left = std::time::Duration::from_secs_f64(left);
                    ui.ctx().request_repaint_after(left);
                }
            }
            Some(Hold::Scroll) => {
                self.speed = velocity;
                self.scroll(delta, pointer.unwrap_or(self.rect.center()), held);
            }
            Some(Hold::Select { .. }) => {
                // Past the edge there is more to select.
                let Some(at) = pointer else { return };
                let past = (at.y - self.rect.bottom()).max(0.0) - (self.rect.top() - at.y).max(0.0);
                if past != 0.0 {
                    self.scroll_history(-past * step * 10.0);
                    self.drag(at, held);
                    ui.ctx().request_repaint();
                }
            }
            None if self.speed != 0.0 => {
                self.scroll(self.speed * step, self.rect.center(), held);
                self.speed *= (-3.0 * step).exp();
                if self.speed.abs() < 20.0 {
                    self.speed = 0.0;
                }
                ui.ctx().request_repaint();
            }
            _ => {}
        }
    }

    pub(super) fn wants_mouse(&self, held: Modifiers) -> bool {
        let mode = *self.pty.term.lock().mode();
        mode.intersects(TermMode::MOUSE_MODE) && !held.shift
    }

    /// Tell the app what the mouse does.
    fn report(&mut self, button: u8, pressed: bool, at: Pos2, held: Modifiers) -> Point {
        let term = self.pty.term.lock();
        let (point, _) = self.cell_at(&term, at);
        let mode = *term.mode();
        let row = point.line.0 + term.grid().display_offset() as i32;
        drop(term);
        let input = keys::mouse(
            button,
            pressed,
            point.column.0,
            row.max(0) as usize,
            held,
            mode,
        );
        self.pty.send(&input);
        point
    }

    /// Move the content down, or let the app do that.
    fn scroll(&mut self, by: f32, at: Pos2, held: Modifiers) {
        let mode = *self.pty.term.lock().mode();
        let reports = self.wants_mouse(held);
        let arrows = mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL);
        if !reports && !arrows {
            return self.scroll_history(by);
        }
        self.unscrolled += by;
        let lines = (self.unscrolled / self.cells.size.y).trunc();
        self.unscrolled -= lines * self.cells.size.y;
        for _ in 0..lines.abs() as usize {
            if reports {
                self.report(if lines > 0.0 { 64 } else { 65 }, true, at, held);
            } else {
                let key = if lines > 0.0 {
                    Key::ArrowUp
                } else {
                    Key::ArrowDown
                };
                let input = keys::key(key, Modifiers::NONE, mode).unwrap_or_default();
                self.pty.send(&input);
            }
        }
    }

    fn scroll_history(&mut self, by: f32) {
        let offset = self.pty.term.lock().grid().display_offset() as f32;
        self.scroll_to(offset * self.cells.size.y + self.shift + by);
    }

    /// How far the end of the output is below the window.
    pub fn scroll_to(&mut self, offset: f32) {
        let mut term = self.pty.term.lock();
        let line = self.cells.size.y;
        let end = term.history_size() as f32 * line;
        if offset <= 0.0 || offset >= end {
            self.speed = 0.0;
        }
        let offset = offset.clamp(0.0, end);
        let lines = (offset / line).floor();
        self.shift = offset - lines * line;
        let now = term.grid().display_offset() as i32;
        term.scroll_display(Scroll::Delta(lines as i32 - now));
    }

    /// The link at a position, and the cells it is in.
    pub fn link(&self, at: Pos2) -> Option<((Point, Point), String)> {
        let term = self.pty.term.lock();
        let (point, _) = self.cell_at(&term, at);
        let grid = term.grid();
        let hyperlink = grid[point].hyperlink();
        let from = term.line_search_left(point);
        let to = term.line_search_right(point);
        // `iter_from` starts after it.
        let first = (from, grid[from].c, grid[from].hyperlink());
        let rest = grid.iter_from(from);
        let cells: Vec<_> = std::iter::once(first)
            .chain(rest.map(|it| (it.point, it.c, it.hyperlink())))
            .take_while(|(at, ..)| *at <= to)
            .collect();
        let here = cells.iter().position(|(at, ..)| *at == point)?;
        // Those around it that `belongs` is true for.
        let around = |belongs: &dyn Fn(usize) -> bool| -> RangeInclusive<usize> {
            let first = (0..here).rev().take_while(|it| belongs(*it)).last();
            let last = (here + 1..cells.len()).take_while(|it| belongs(*it)).last();
            first.unwrap_or(here)..=last.unwrap_or(here)
        };
        if let Some(link) = hyperlink {
            let same = around(&|it| cells[it].2.as_ref() == Some(&link));
            let range = (cells[*same.start()].0, cells[*same.end()].0);
            return Some((range, link.uri().to_string()));
        }
        let part = |c: char| !c.is_whitespace() && !c.is_control() && !"\"'<>`|│".contains(c);
        if !part(cells[here].1) {
            return None;
        }
        let word = around(&|it| part(cells[it].1));
        let start = *word.start();
        let text: Vec<char> = word.map(|it| cells[it].1).collect();
        let starts = |it: &usize| {
            let rest: String = text[*it..].iter().take(8).collect();
            rest.starts_with("http://") || rest.starts_with("https://")
        };
        let first = (0..text.len()).rfind(starts)?;
        let mut link: String = text[first..].iter().collect();
        while link.ends_with(['.', ',', ';', ':', '!', '?', ']', '}'])
            || (link.ends_with(')') && !link.contains('('))
        {
            link.pop();
        }
        let first = start + first;
        let last = first + link.chars().count() - 1;
        (first..=last)
            .contains(&here)
            .then(|| ((cells[first].0, cells[last].0), link))
    }

    fn paint(&mut self, ui: &Ui, now: f64, pointer: Option<Pos2>, link: Option<(Point, Point)>) {
        let painter = ui
            .painter()
            .with_clip_rect(self.rect.intersect(ui.clip_rect()));
        let term = self.pty.term.lock();
        let pixels = ui.ctx().pixels_per_point();
        let alone = term.mode().contains(TermMode::ALT_SCREEN);
        let top = -(term.grid().display_offset() as i32);
        let found = self.search.as_mut().map(|it| {
            let first = Line(top - 1).max(term.topmost_line());
            it.matches(&term, first, Line(top) + term.screen_lines() - 1)
        });
        let marks = Marks {
            focused: self.focused,
            shift: match alone {
                true => 0.0,
                false => (self.shift * pixels).round() / pixels,
            },
            link,
            found: found.unwrap_or_default(),
        };
        let corner = (self.corner().to_vec2() * pixels).round() / pixels;
        let rect = Rect::from_min_max(corner.to_pos2(), self.rect.max);
        let below =
            painter.with_clip_rect(self.rect.with_min_y(rect.top()).intersect(ui.clip_rect()));
        self.cells.paint(&below, rect, &term, &marks);

        let history = term.history_size() as f32;
        let offset = term.grid().display_offset() as f32 + self.shift / self.cells.size.y;
        let bar = self.scrollbar();
        let grabbed = self.hold == Some(Hold::Scrollbar);
        let hovered =
            grabbed || (self.hold.is_none() && pointer.is_some_and(|it| bar.contains(it)));
        if history > 0.0 && !alone && (offset > 0.0 || hovered) {
            let all = history + self.size.1 as f32;
            let length = (bar.height() * self.size.1 as f32 / all).max(28.0);
            let top = (history - offset) / history * (bar.height() - length);
            let thumb = Rect::from_min_size(
                pos2(bar.right() - SCROLLBAR - 3.0, bar.top() + top + 3.0),
                vec2(SCROLLBAR, length - 6.0),
            );
            let color = theme::LIGHT.gamma_multiply(if hovered { 0.6 } else { 0.35 });
            painter.rect_filled(thumb, SCROLLBAR / 2.0, color);
        }

        if let Some(since) = self.bell {
            let left = 1.0 - (now - since) / BELL;
            if left > 0.0 {
                let light = theme::LIGHT.gamma_multiply(0.12 * left as f32);
                painter.rect_filled(self.rect, 0.0, light);
                ui.ctx().request_repaint();
            } else {
                self.bell = None;
            }
        }
    }
}
