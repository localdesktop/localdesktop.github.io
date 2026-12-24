//! What the colors of a terminal look like.

use alacritty_terminal::{
    term::color::Colors,
    vte::ansi::{Color, NamedColor, Rgb},
};
use egui::Color32;

use crate::android::desktop::shell::theme;

/// Made for `theme::NIGHT`.
const NAMED: [u32; 16] = [
    0x26343a, 0xf27d6e, 0x4ccb62, 0xe3bd57, 0x4f96ee, 0xc793ee, 0x4cc5c9, 0xb9c8cd, //
    0x6d8088, 0xff9f92, 0x86ec97, 0xf6d984, 0x9accff, 0xdfb8ff, 0x8be4e4, 0xf5fbfd,
];
const TEXT: u32 = 0xdbe6ea;

fn hex(color: u32) -> Rgb {
    let [_, r, g, b] = color.to_be_bytes();
    Rgb { r, g, b }
}

/// By its index in `Colors`.
pub fn default(index: usize) -> Rgb {
    const DIM_BLACK: usize = NamedColor::DimBlack as usize;
    const DIM_WHITE: usize = NamedColor::DimWhite as usize;
    match index {
        0..16 => hex(NAMED[index]),
        16..232 => {
            let level = |step: usize| [0, 95, 135, 175, 215, 255][(index - 16) / step % 6];
            Rgb {
                r: level(36),
                g: level(6),
                b: level(1),
            }
        }
        232..256 => {
            let level = 8 + 10 * (index - 232) as u8;
            Rgb {
                r: level,
                g: level,
                b: level,
            }
        }
        DIM_BLACK..=DIM_WHITE => hex(NAMED[index - DIM_BLACK]) * 0.66,
        _ if index == NamedColor::Background as usize => {
            let [r, g, b, _] = theme::NIGHT.to_array();
            Rgb { r, g, b }
        }
        _ if index == NamedColor::DimForeground as usize => hex(TEXT) * 0.66,
        _ => hex(TEXT),
    }
}

/// `colors` are those that an app changed.
pub fn resolve(color: Color, colors: &Colors) -> Color32 {
    let known = |index: usize| colors[index].unwrap_or_else(|| default(index));
    let Rgb { r, g, b } = match color {
        Color::Spec(color) => color,
        Color::Named(name) => known(name as usize),
        Color::Indexed(index) => known(index as usize),
    };
    Color32::from_rgb(r, g, b)
}
