//! Does sums while they are typed.

use std::f64::consts::{E, PI};

/// Of a sum, in bytes. A bracket in a bracket takes some of the stack.
const LONGEST: usize = 200;

/// The result, if this is a sum: a number alone isn't.
pub fn calculate(text: &str) -> Option<String> {
    let mut sum = Sum {
        rest: text,
        is_one: false,
    };
    let value = (text.len() < LONGEST).then(|| sum.add())??;
    if !sum.rest.trim().is_empty() || !sum.is_one || !value.is_finite() {
        return None;
    }
    if value.fract() == 0.0 && value.abs() < 1e15 {
        // Not -0.
        return Some((value + 0.0).to_string());
    }
    // More digits than these aren't right anymore, such as in 0.1 + 0.2.
    let rounded: f64 = format!("{value:.11e}").parse().ok()?;
    Some(match value.abs() {
        1e15.. => format!("{rounded:e}"),
        _ => rounded.to_string(),
    })
}

struct Sum<'a> {
    rest: &'a str,
    /// It has something to do.
    is_one: bool,
}

impl Sum<'_> {
    /// Go past one of these if it is next.
    fn take(&mut self, words: &[&str]) -> Option<usize> {
        let rest = self.rest.trim_start();
        let found = words.iter().position(|it| rest.starts_with(it))?;
        self.rest = &rest[words[found].len()..];
        Some(found)
    }

    fn add(&mut self) -> Option<f64> {
        let mut value = self.multiply()?.0;
        while let Some(sign) = self.take(&["+", "-", "−"]) {
            self.is_one = true;
            let (mut other, is_percent) = self.multiply()?;
            // 200 + 10% is 220.
            if is_percent {
                other *= value;
            }
            value += if sign == 0 { other } else { -other };
        }
        Some(value)
    }

    /// And whether it is nothing but a percentage.
    fn multiply(&mut self) -> Option<(f64, bool)> {
        let (mut value, mut is_percent) = self.raise()?;
        while let Some(sign) = self.take(&["*", "×", "·", "of ", "/", "÷"]) {
            (self.is_one, is_percent) = (true, false);
            let other = self.raise()?.0;
            value = if sign < 4 {
                value * other
            } else {
                value / other
            };
        }
        Some((value, is_percent))
    }

    fn raise(&mut self) -> Option<(f64, bool)> {
        if self.take(&["-", "−"]).is_some() {
            return self.raise().map(|(it, is_percent)| (-it, is_percent));
        }
        let mut value = self.number()?;
        if self.take(&["^"]).is_some() {
            self.is_one = true;
            value = value.powf(self.raise()?.0);
        }
        let is_percent = self.take(&["%"]).is_some();
        Some((if is_percent { value / 100.0 } else { value }, is_percent))
    }

    fn number(&mut self) -> Option<f64> {
        type Function = fn(f64) -> f64;
        const FUNCTIONS: [(&str, Function); 7] = [
            ("(", |it| it),
            ("sqrt(", f64::sqrt),
            ("sin(", f64::sin),
            ("cos(", f64::cos),
            ("tan(", f64::tan),
            ("ln(", f64::ln),
            ("log(", f64::log10),
        ];
        if let Some(function) = self.take(&FUNCTIONS.map(|it| it.0)) {
            let value = self.add()?;
            self.take(&[")"])?;
            self.is_one = true;
            return Some(FUNCTIONS[function].1(value));
        }
        if let Some(constant) = self.take(&["pi", "π", "e"]) {
            return Some([PI, PI, E][constant]);
        }
        let rest = self.rest.trim_start();
        let end = rest.find(|it: char| !it.is_ascii_digit() && it != '.');
        let (number, rest) = rest.split_at(end.unwrap_or(rest.len()));
        self.rest = rest;
        number.parse().ok()
    }
}
