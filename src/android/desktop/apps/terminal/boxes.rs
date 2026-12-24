//! Lines, blocks and such that have to touch those in the cells next to them. Fonts leave gaps.

use egui::{vec2, Color32, Mesh, Pos2, Rect, Shape, Stroke};

/// The lines from the middle of a cell to its left, top, right and bottom, two bits each: none,
/// light, heavy or double. From U+2500 on. The rest are curves and diagonals.
#[rustfmt::skip]
const LINES: [u8; 128] = [
    17, 34, 68, 136, 17, 34, 68, 136, 17, 34, 68, 136, 80, 96, 144, 160,
    65, 66, 129, 130, 20, 36, 24, 40, 5, 6, 9, 10, 84, 100, 88, 148,
    152, 104, 164, 168, 69, 70, 73, 133, 137, 74, 134, 138, 81, 82, 97, 98,
    145, 146, 161, 162, 21, 22, 37, 38, 25, 26, 41, 42, 85, 86, 101, 102,
    89, 149, 153, 90, 105, 150, 165, 106, 166, 154, 169, 170, 17, 34, 68, 136,
    51, 204, 112, 208, 240, 67, 193, 195, 52, 28, 60, 7, 13, 15, 116, 220,
    252, 71, 205, 207, 115, 209, 243, 55, 29, 63, 119, 221, 255, 0, 0, 0,
    0, 0, 0, 0, 1, 4, 16, 64, 2, 8, 32, 128, 33, 132, 18, 72,
];

/// Collects what is drawn in one color of one cell, in pixels from its corner.
pub struct Canvas<'a> {
    pub mesh: &'a mut Mesh,
    pub shapes: &'a mut Vec<Shape>,
    pub corner: Pos2,
    pub scale: f32,
    pub color: Color32,
}

impl Canvas<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.corner + vec2(x, y) / self.scale
    }

    pub fn fill(&mut self, x: [i32; 2], y: [i32; 2]) {
        let min = self.at(x[0] as f32, y[0] as f32);
        let max = self.at(x[1] as f32, y[1] as f32);
        self.mesh
            .add_colored_rect(Rect::from_min_max(min, max), self.color);
    }

    fn line(&mut self, points: &[(f32, f32)], width: i32) {
        let points = points.iter().map(|(x, y)| self.at(*x, *y)).collect();
        let stroke = Stroke::new(width as f32 / self.scale, self.color);
        self.shapes.push(Shape::line(points, stroke));
    }

    /// Returns whether this character is one of those we draw.
    pub fn draw(&mut self, c: char, w: i32, h: i32) -> bool {
        let line = (w as f32 / 8.0).round().max(1.0) as i32;
        let (width, height) = (w as f32, h as f32);
        let part = |of: i32, parts: u32| (of as f32 * parts as f32 / 8.0).round() as i32;
        let code = c as u32;
        match code {
            0x2571..=0x2573 => {
                if code != 0x2572 {
                    self.line(&[(0.0, height), (width, 0.0)], line);
                }
                if code != 0x2571 {
                    self.line(&[(0.0, 0.0), (width, height)], line);
                }
            }
            0x256d..=0x2570 => self.arc(code - 0x256d, w, h, line),
            0x2500..=0x257f => {
                let dashes = match code {
                    0x2504..=0x2507 => 3,
                    0x2508..=0x250b => 4,
                    0x254c..=0x254f => 2,
                    _ => 1,
                };
                self.lines(LINES[code as usize - 0x2500], w, h, line, dashes);
            }
            0x2580 => self.fill([0, w], [0, part(h, 4)]),
            0x2581..=0x2588 => self.fill([0, w], [h - part(h, code - 0x2580), h]),
            0x2589..=0x258f => self.fill([0, part(w, 0x2590 - code)], [0, h]),
            0x2590 => self.fill([part(w, 4), w], [0, h]),
            0x2591..=0x2593 => {
                let color = self.color;
                self.color = color.gamma_multiply((code - 0x2590) as f32 / 4.0);
                self.fill([0, w], [0, h]);
                self.color = color;
            }
            0x2594 => self.fill([0, w], [0, part(h, 1)]),
            0x2595 => self.fill([w - part(w, 1), w], [0, h]),
            0x2596..=0x259f => {
                // Top left, top right, bottom left and bottom right.
                let quarters = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14][code as usize - 0x2596];
                let (x, y) = ([0, part(w, 4), w], [0, part(h, 4), h]);
                for quarter in (0..4).filter(|it| quarters >> it & 1 != 0) {
                    let (column, row) = (quarter % 2, quarter / 2);
                    self.fill([x[column], x[column + 1]], [y[row], y[row + 1]]);
                }
            }
            0x2800..=0x28ff => {
                let dot = (w / 5).max(1);
                for bit in (0..8).filter(|it| code >> it & 1 != 0) {
                    let (column, row) = match bit {
                        6 | 7 => (bit - 6, 3),
                        _ => (bit / 3, bit % 3),
                    };
                    let x = (w * (2 * column + 1) - 2 * dot) / 4 + dot / 4;
                    let y = (h * (2 * row + 1) - 4 * dot) / 8;
                    self.fill([x, x + dot], [y, y + dot]);
                }
            }
            // The arrows of Powerline.
            0xe0b0..=0xe0b3 => {
                let (from, to) = if code < 0xe0b2 {
                    (0.0, width)
                } else {
                    (width, 0.0)
                };
                let points = [(from, 0.0), (to, height / 2.0), (from, height)];
                if code % 2 == 0 {
                    let points = points.map(|(x, y)| self.at(x, y)).to_vec();
                    self.shapes
                        .push(Shape::convex_polygon(points, self.color, Stroke::NONE));
                } else {
                    self.line(&points, line);
                }
            }
            _ => return false,
        }
        true
    }

    /// A quarter of a circle with straight ends, by the side it opens to: bottom right, bottom
    /// left, top left or top right.
    fn arc(&mut self, corner: u32, w: i32, h: i32, line: i32) {
        let half = line as f32 / 2.0;
        let (x, y) = (
            ((w - line) / 2) as f32 + half,
            ((h - line) / 2) as f32 + half,
        );
        let radius = x.min(y);
        let right = if matches!(corner, 0 | 3) { 1.0 } else { -1.0 };
        let down = if corner < 2 { 1.0 } else { -1.0 };
        let (end_x, end_y) = (
            if right > 0.0 { w as f32 } else { 0.0 },
            if down > 0.0 { h as f32 } else { 0.0 },
        );
        let mut points = vec![(x, end_y)];
        for step in 0..=8 {
            let angle = std::f32::consts::FRAC_PI_2 * step as f32 / 8.0;
            points.push((
                x + right * radius * (1.0 - angle.cos()),
                y + down * radius * (1.0 - angle.sin()),
            ));
        }
        points.push((end_x, y));
        self.line(&points, line);
    }

    fn lines(&mut self, lines: u8, w: i32, h: i32, line: i32, dashes: i32) {
        let weights = [0, 2, 4, 6].map(|shift| lines >> shift & 3);
        // Where the strokes of a line are, across it and from the middle.
        let strokes = |weight: u8| -> &[[i32; 2]] {
            match weight {
                0 => &[],
                1 => &[[0, 1]],
                2 => &[[-1, 2]],
                _ => &[[-1, 0], [1, 2]],
            }
        };
        for (side, weight) in weights.into_iter().enumerate() {
            let across = side % 2 == 0;
            let backwards = side < 2;
            let (length, middle, other) = match across {
                true => (w, (w - line) / 2, (h - line) / 2),
                false => (h, (h - line) / 2, (w - line) / 2),
            };
            // The lines it meets, above it or to its left first.
            let crossing = match across {
                true => [weights[1], weights[3]],
                false => [weights[0], weights[2]],
            };
            let opposite = weights[(side + 2) % 4];
            for (index, stroke) in strokes(weight).iter().enumerate() {
                // Up to the near stroke of a double line it doesn't cross, or else the far one.
                let near = match weight {
                    3 => crossing[index] == 3,
                    _ => crossing == [3, 3] && opposite == 0,
                };
                let met = crossing.iter().flat_map(|it| strokes(*it));
                let met = met.chain(&[[0, 1]]);
                let end = match (near, backwards) {
                    (true, true) => 0,
                    (true, false) => 1,
                    (false, true) => met.map(|it| it[1]).max().unwrap_or(1),
                    (false, false) => met.map(|it| it[0]).min().unwrap_or(0),
                };
                let end = middle + end * line;
                let along = if backwards { [0, end] } else { [end, length] };
                let beside = stroke.map(|it| other + it * line);
                if dashes > 1 {
                    // Both halves draw all of them, on top of each other.
                    for dash in 0..dashes {
                        let from = (length * dash + line) / dashes;
                        let along = [from, from + length / dashes - line];
                        self.stroke(across, along, beside);
                    }
                } else {
                    self.stroke(across, along, beside);
                }
            }
        }
    }

    fn stroke(&mut self, across: bool, along: [i32; 2], beside: [i32; 2]) {
        match across {
            true => self.fill(along, beside),
            false => self.fill(beside, along),
        }
    }
}
