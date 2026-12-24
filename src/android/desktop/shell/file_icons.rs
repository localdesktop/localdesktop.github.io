//! The pictures of folders and files.

use egui::{Context, TextureHandle};

use super::icons::{lines, tinted};

/// A sheet of paper with a corner folded over.
const SHEET: &str = r##"<path d="M16 5h23l13 13v39a4 4 0 0 1-4 4H16a4 4 0 0 1-4-4V9a4 4 0 0 1 4-4z" fill-opacity=".12"/><path d="M16 4h23l13 13v39a4 4 0 0 1-4 4H16a4 4 0 0 1-4-4V8a4 4 0 0 1 4-4z" fill="#fff" stroke="#c3c5c9"/><path d="M39 4v9a4 4 0 0 0 4 4h9z" fill="#dcdee1"/>"##;
const FOLDER: &str = r##"<linearGradient id="a" x2="0" y2="1"><stop stop-color="#fff" stop-opacity=".22"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient><path d="M4 14a5 5 0 0 1 5-5h12.3a5 5 0 0 1 3.3 1.2l3 2.6a5 5 0 0 0 3.3 1.2H55a5 5 0 0 1 5 5v32a5 5 0 0 1-5 5H9a5 5 0 0 1-5-5z" fill="#2b6f9e"/><path d="M4 25a5 5 0 0 1 5-5h46a5 5 0 0 1 5 5v26a5 5 0 0 1-5 5H9a5 5 0 0 1-5-5z" fill="#5aa9dc"/><path d="M4 25a5 5 0 0 1 5-5h46a5 5 0 0 1 5 5v26a5 5 0 0 1-5 5H9a5 5 0 0 1-5-5z" fill="url(#a)"/>"##;

/// `symbol` is one of `icons::SYMBOLS` that tells what is in it, or empty.
pub fn picture(ctx: &Context, folder: bool, symbol: &str, size: f32) -> TextureHandle {
    let draw = || {
        let lines = lines(symbol);
        let (base, x, y, color) = match folder {
            true => (FOLDER, 20.0, 26.0, "#1d4e70"),
            false => (SHEET, 20.0, 25.0, "#85888e"),
        };
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">{base}<path d="{lines}" transform="translate({x} {y})" fill="none" stroke="{color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"##
        )
    };
    let kind = if folder { "folder" } else { "sheet" };
    tinted(ctx, &format!("{kind} {symbol}"), draw, size)
}
