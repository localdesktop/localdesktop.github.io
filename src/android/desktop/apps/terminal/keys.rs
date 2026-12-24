//! What keys and the mouse send to the programs in a terminal, the same as xterm.

use alacritty_terminal::term::TermMode;
use egui::{Key, Modifiers};

/// Characters of a US keyboard, each followed by what it is with Shift.
const SHIFTED: &str = "`~1!2@3#4$5%6^7&8*9(0)-_=+[{]}\\|;:'\",<.>/?";

/// A key that types no text, or that is held together with Ctrl or Alt.
pub fn key(key: Key, held: Modifiers, mode: TermMode) -> Option<Vec<u8>> {
    let modifier = 1 + held.shift as u8 + 2 * held.alt as u8 + 4 * held.ctrl as u8;
    let letter = |letter: char| match modifier {
        1 if mode.contains(TermMode::APP_CURSOR) => format!("\x1bO{letter}"),
        1 => format!("\x1b[{letter}"),
        _ => format!("\x1b[1;{modifier}{letter}"),
    };
    let function = |letter: char| match modifier {
        1 => format!("\x1bO{letter}"),
        _ => format!("\x1b[1;{modifier}{letter}"),
    };
    let number = |number: u8| match modifier {
        1 => format!("\x1b[{number}~"),
        _ => format!("\x1b[{number};{modifier}~"),
    };
    let escape = if held.alt { "\x1b" } else { "" };
    let text = match key {
        Key::ArrowUp => letter('A'),
        Key::ArrowDown => letter('B'),
        Key::ArrowRight => letter('C'),
        Key::ArrowLeft => letter('D'),
        Key::Home => letter('H'),
        Key::End => letter('F'),
        Key::F1 => function('P'),
        Key::F2 => function('Q'),
        Key::F3 => function('R'),
        Key::F4 => function('S'),
        Key::F5 => number(15),
        Key::F6 => number(17),
        Key::F7 => number(18),
        Key::F8 => number(19),
        Key::F9 => number(20),
        Key::F10 => number(21),
        Key::F11 => number(23),
        Key::F12 => number(24),
        Key::Insert => number(2),
        Key::Delete => number(3),
        Key::PageUp => number(5),
        Key::PageDown => number(6),
        Key::Enter => format!("{escape}\r"),
        Key::Escape => format!("{escape}\x1b"),
        Key::Tab if held.shift => "\x1b[Z".into(),
        Key::Tab => format!("{escape}\t"),
        Key::Backspace if held.ctrl => format!("{escape}\x08"),
        Key::Backspace => format!("{escape}\x7f"),
        _ if held.ctrl || held.alt => {
            let name = if key == Key::Space {
                " "
            } else {
                key.symbol_or_name()
            };
            let mut chars = name.chars();
            let (Some(typed), None) = (chars.next(), chars.next()) else {
                return None;
            };
            let mut typed = typed.to_ascii_lowercase();
            if held.shift {
                let mut pairs = SHIFTED.chars();
                let shifted = pairs.find(|it| *it == typed).and_then(|_| pairs.next());
                typed = shifted.unwrap_or(typed.to_ascii_uppercase());
            }
            return Some(character(typed, held));
        }
        _ => return None,
    };
    Some(text.into_bytes())
}

/// A character that is typed while Ctrl or Alt is held.
pub fn character(typed: char, held: Modifiers) -> Vec<u8> {
    let sent = match typed {
        _ if !held.ctrl => typed,
        ' ' | '2' => '\0',
        '3'..='7' => (typed as u8 - b'3' + 0x1b) as char,
        '8' | '?' => '\x7f',
        '/' => '\x1f',
        '@'..='~' => (typed as u8 & 0x1f) as char,
        _ => typed,
    };
    let escape = if held.alt { "\x1b" } else { "" };
    format!("{escape}{sent}").into_bytes()
}

pub fn paste(text: &str, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        // It must not be able to end the paste itself.
        let text = text.replace(['\x1b', '\x03'], "");
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

/// A button at a cell, counted from 0. 32 is added to `button` for moving, 64 for the wheel.
pub fn mouse(
    button: u8,
    pressed: bool,
    column: usize,
    row: usize,
    held: Modifiers,
    mode: TermMode,
) -> Vec<u8> {
    let held = 4 * held.shift as u8 + 8 * held.alt as u8 + 16 * held.ctrl as u8;
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if pressed { 'M' } else { 'm' };
        let (button, column, row) = (button + held, column + 1, row + 1);
        return format!("\x1b[<{button};{column};{row}{end}").into_bytes();
    }
    let button = if pressed { button } else { 3 };
    let place = |at: usize| (at + 33).min(255) as u8;
    vec![
        0x1b,
        b'[',
        b'M',
        32 + button + held,
        place(column),
        place(row),
    ]
}
