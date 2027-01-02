//! Draws the cells of a terminal.

use alacritty_terminal::{
    grid::Dimensions,
    index::{Column, Line, Point},
    term::{
        cell::{Cell, Flags},
        color::Colors,
        search::Match,
    },
    vte::ansi::{Color, CursorShape, NamedColor},
    Term,
};
use egui::{
    text::{LayoutJob, TextFormat},
    vec2, Color32, Context, FontId, Mesh, Painter, Pos2, Rect, Shape, Vec2,
};

use super::{boxes::Canvas, colors, pty::Listener};
use crate::android::desktop::shell::theme;

/// Behind selected text.
const SELECTED: Color32 = Color32::from_rgb(0x2a, 0x5a, 0x3a);
/// Behind what a search found, and the match that is chosen.
const FOUND: Color32 = Color32::from_rgb(0x5e, 0x4d, 0x1d);
const CHOSEN: Color32 = Color32::from_rgb(0xf0, 0xc2, 0x4b);

/// The size of a cell is a whole number of pixels, and the size of the font follows from that.
#[derive(Clone, PartialEq)]
pub struct Cells {
    pub size: Vec2,
    scale: f32,
    font: FontId,
    bold: FontId,
}

/// What to show besides the cells themselves.
pub struct Marks {
    pub focused: bool,
    /// How far the content is moved down, to scroll by less than a line.
    pub shift: f32,
    /// The link under the pointer.
    pub link: Option<(Point, Point)>,
    /// From the top to the bottom.
    pub found: Vec<Match>,
}

impl Cells {
    pub fn new(ctx: &Context, size: f32) -> Self {
        let scale = ctx.pixels_per_point();
        let probe = FontId::monospace(size);
        let (width, height) =
            ctx.fonts_mut(|it| (it.glyph_width(&probe, '0'), it.row_height(&probe)));
        let cell = (vec2(width, height) * scale).round().max(Vec2::splat(1.0)) / scale;
        let size = size * cell.x / width;
        Self {
            size: cell,
            scale,
            font: FontId::monospace(size),
            bold: theme::bold_mono_font(size),
        }
    }

    /// In pixels.
    fn pixels(&self) -> (i32, i32) {
        let size = (self.size * self.scale).round();
        (size.x as i32, size.y as i32)
    }

    pub fn paint(&self, painter: &Painter, rect: Rect, term: &Term<Listener>, marks: &Marks) {
        let content = term.renderable_content();
        let offset = content.display_offset as i32;
        let mut row = Row {
            cells: self,
            painter,
            mesh: Mesh::default(),
            shapes: Vec::new(),
            texts: Vec::new(),
        };
        let first = if marks.shift > 0.0 { -1 } else { 0 };
        for index in first..term.screen_lines() as i32 {
            let line = Line(index - offset);
            if line < term.topmost_line() {
                continue;
            }
            let corner = rect.min + vec2(0.0, index as f32 * self.size.y + marks.shift);
            let look = |cell: &Cell, column: usize| {
                let point = Point::new(line, Column(column));
                let mut look = Look::new(cell, content.colors);
                let next = marks.found.partition_point(|it| *it.end() < point);
                let found = marks.found.get(next).is_some_and(|it| it.contains(&point));
                let selected = content.selection.is_some_and(|it| it.contains(point));
                match (found, selected) {
                    (true, true) => (look.color, look.ground) = (theme::NIGHT, CHOSEN),
                    (true, false) => look.ground = FOUND,
                    (false, true) => look.ground = SELECTED,
                    _ => {}
                }
                if marks
                    .link
                    .is_some_and(|(from, to)| (from..=to).contains(&point))
                {
                    look.lines |= Flags::UNDERLINE;
                }
                if content.cursor.point == point {
                    look.cursor = match content.cursor.shape {
                        CursorShape::Block if !marks.focused => CursorShape::HollowBlock,
                        shape => shape,
                    };
                }
                if look.cursor == CursorShape::Block {
                    look.ground = theme::LIGHT;
                    look.color = theme::NIGHT;
                }
                look
            };
            row.paint(corner, &term.grid()[line][..], look);
        }
        let Row {
            mesh,
            shapes,
            texts,
            ..
        } = row;
        painter.add(Shape::mesh(mesh));
        painter.extend(shapes);
        painter.extend(texts);
    }
}

/// How one cell looks.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    color: Color32,
    ground: Color32,
    bold: bool,
    italic: bool,
    /// Under or through the text.
    lines: Flags,
    line_color: Color32,
    cursor: CursorShape,
}

impl Look {
    fn new(cell: &Cell, known: &Colors) -> Self {
        let flags = cell.flags;
        let mut color = colors::resolve(cell.fg, known);
        let mut ground = match cell.bg {
            // An app can only change it for all of the terminal, which looks broken at its edges.
            Color::Named(NamedColor::Background) => theme::NIGHT,
            color => colors::resolve(color, known),
        };
        if flags.contains(Flags::DIM) {
            color = color.lerp_to_gamma(ground, 0.4);
        }
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut color, &mut ground);
        }
        let line_color = cell.underline_color();
        Self {
            color,
            ground,
            bold: flags.contains(Flags::BOLD),
            italic: flags.contains(Flags::ITALIC),
            lines: flags & (Flags::ALL_UNDERLINES | Flags::STRIKEOUT),
            line_color: line_color.map_or(color, |it| colors::resolve(it, known)),
            cursor: CursorShape::Hidden,
        }
    }

    fn format(&self, cells: &Cells) -> TextFormat {
        TextFormat {
            font_id: if self.bold { &cells.bold } else { &cells.font }.clone(),
            color: self.color,
            italics: self.italic,
            line_height: Some(cells.size.y),
            ..Default::default()
        }
    }
}

struct Row<'a> {
    cells: &'a Cells,
    painter: &'a Painter,
    /// Backgrounds, lines and blocks, below the text.
    mesh: Mesh,
    shapes: Vec<Shape>,
    texts: Vec<Shape>,
}

impl Row<'_> {
    fn canvas(&mut self, corner: Pos2, color: Color32) -> Canvas<'_> {
        Canvas {
            mesh: &mut self.mesh,
            shapes: &mut self.shapes,
            corner,
            scale: self.cells.scale,
            color,
        }
    }

    fn paint(&mut self, corner: Pos2, row: &[Cell], look: impl Fn(&Cell, usize) -> Look) {
        let cells = self.cells;
        let (width, height) = cells.pixels();
        let mut job = LayoutJob {
            break_on_newline: false,
            ..Default::default()
        };
        let mut text = String::new();
        // Of `text`. Spaces take on that of the text before them.
        let mut format: Option<(Look, TextFormat)> = None;

        let mut looks: Vec<Look> = Vec::with_capacity(row.len());
        for (column, cell) in row.iter().enumerate() {
            looks.push(match looks.last() {
                Some(wide) if cell.flags.contains(Flags::WIDE_CHAR_SPACER) => *wide,
                _ => look(cell, column),
            });
        }
        let mut left = 0;
        for same in looks.chunk_by(|a, b| a.ground == b.ground) {
            let right = left + same.len() as i32 * width;
            if same[0].ground != theme::NIGHT {
                let mut canvas = self.canvas(corner, same[0].ground);
                canvas.fill([left, right], [0, height]);
            }
            left = right;
        }

        for (column, cell) in row.iter().enumerate() {
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                text.push(' ');
                continue;
            }
            let look = looks[column];
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let room = if wide { 2 * width } else { width };
            let corner = corner + vec2(column as f32 * cells.size.x, 0.0);
            let mut canvas = self.canvas(corner, look.line_color);
            canvas.decorate(look.lines, room, height);
            canvas.color = theme::LIGHT;
            canvas.cursor(look.cursor, room, height);
            canvas.color = look.color;

            let c = cell.c;
            let hidden = cell.flags.contains(Flags::HIDDEN);
            if hidden || matches!(c, ' ' | '\t' | '\0') || canvas.draw(c, width, height) {
                text.push(' ');
                continue;
            }
            let font = if look.bold { &cells.bold } else { &cells.font };
            let fits = c.is_ascii() || {
                let advance = self.painter.fonts_mut(|it| it.glyph_width(font, c));
                !wide && (advance - cells.size.x).abs() < 0.01
            };
            if !fits {
                text.push(' ');
                // The symbols of Nerd Fonts are wider than a cell, and mostly have a space behind them.
                let is_symbol = matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..);
                let is_free = row.get(column + 1).is_some_and(|it| it.c == ' ')
                    && looks[column + 1].ground == look.ground;
                let room = if is_symbol && is_free {
                    2 * width
                } else {
                    room
                };
                self.glyph(cell, &look, corner, room as f32 / cells.scale);
                continue;
            }
            let same = format.as_ref().is_some_and(|(it, _)| {
                (it.color, it.bold, it.italic) == (look.color, look.bold, look.italic)
            });
            if !same {
                let new = look.format(cells);
                if let Some((_, format)) = format.replace((look, new)) {
                    job.append(&std::mem::take(&mut text), 0.0, format);
                } else if !text.is_empty() {
                    job.append(&std::mem::take(&mut text), 0.0, look.format(cells));
                }
            }
            text.push(c);
            text.extend(cell.zerowidth().into_iter().flatten());
        }
        if let Some((_, format)) = format {
            job.append(text.trim_end(), 0.0, format);
            let galley = self.painter.layout_job(job);
            self.texts
                .push(Shape::galley(corner, galley, Color32::WHITE));
        }
    }

    /// One from another font, in the middle of its cell.
    fn glyph(&mut self, cell: &Cell, look: &Look, corner: Pos2, room: f32) {
        let text: String = std::iter::once(cell.c)
            .chain(cell.zerowidth().into_iter().flatten().copied())
            .collect();
        let mut format = look.format(self.cells);
        let layout = |format: TextFormat| {
            self.painter
                .layout_job(LayoutJob::single_section(text.clone(), format))
        };
        let mut galley = layout(format.clone());
        if galley.size().x > room {
            format.font_id.size *= room / galley.size().x;
            galley = layout(format);
        }
        let gap = (room - galley.size().x) / 2.0;
        let corner = corner + vec2(gap, 0.0);
        self.texts
            .push(Shape::galley(corner, galley, Color32::WHITE));
    }
}

impl Canvas<'_> {
    fn decorate(&mut self, lines: Flags, w: i32, h: i32) {
        if lines.is_empty() {
            return;
        }
        let line = (h / 18).max(1);
        let bottom = h - line;
        if lines.contains(Flags::STRIKEOUT) {
            let middle = h * 11 / 20;
            self.fill([0, w], [middle, middle + line]);
        }
        if lines.contains(Flags::DOUBLE_UNDERLINE) {
            self.fill([0, w], [bottom - 2 * line, bottom - line]);
            self.fill([0, w], [bottom, h]);
        } else if lines.contains(Flags::UNDERCURL) {
            for step in 0..w / line {
                let up = [0, 1, 2, 1][step as usize % 4] * line;
                let x = step * line;
                self.fill([x, x + line], [bottom - up, h - up]);
            }
        } else if lines.intersects(Flags::DOTTED_UNDERLINE | Flags::DASHED_UNDERLINE) {
            let dash = if lines.contains(Flags::DOTTED_UNDERLINE) {
                line
            } else {
                w / 4
            };
            for x in (0..w).step_by(2 * dash.max(1) as usize) {
                self.fill([x, (x + dash).min(w)], [bottom - line, bottom]);
            }
        } else if lines.contains(Flags::UNDERLINE) {
            self.fill([0, w], [bottom - line, bottom]);
        }
    }

    fn cursor(&mut self, shape: CursorShape, w: i32, h: i32) {
        let line = (h / 14).max(1);
        match shape {
            CursorShape::Beam => self.fill([0, line], [0, h]),
            CursorShape::Underline => self.fill([0, w], [h - line, h]),
            CursorShape::HollowBlock => {
                self.fill([0, w], [0, 1]);
                self.fill([0, w], [h - 1, h]);
                self.fill([0, 1], [1, h - 1]);
                self.fill([w - 1, w], [1, h - 1]);
            }
            CursorShape::Block | CursorShape::Hidden => {}
        }
    }
}
