use std::{fs::File, io::Write, path::Path};

use android_activity::input::Keycode;
use egui::{Key, Modifiers};
use kbvm::{
    lookup::LookupTable,
    state_machine::{Direction, Event, State, StateMachine},
    xkb::{
        compose::{self, ComposeTable, FeedResult},
        diagnostic::WriteToLog,
        rmlvo::Group,
        Context,
    },
    Components, ModifierMask,
};
use rustix::fs::{memfd_create, MemfdFlags};

use crate::core::config::arch_fs_root;

pub const ESCAPE: u32 = 1;
pub const BACKSPACE: u32 = 14;
const TAB: u32 = 15;
const ENTER: u32 = 28;
pub const LEFT_CTRL: u32 = 29;
pub const LEFT_SHIFT: u32 = 42;
pub const LEFT_ALT: u32 = 56;
const ALT_GR: u32 = 100;
/// `KEY_LEFTMETA` and `KEY_RIGHTMETA`.
pub const SUPER: [u32; 2] = [125, 126];
/// What shortcuts call keys that have no name, or another one in each layout: the one above Tab.
const NAMES: [(u32, &str); 2] = [(41, "`"), (99, "Print")];
/// The keys that turn a lock on, which a modifier tells about.
const LOCKS: [(u32, ModifierMask); 2] = [(58, ModifierMask::LOCK), (69, ModifierMask::NUM_LOCK)];
/// The letters and digits on a US keyboard, and the key each row starts with.
const LETTERS: [(u32, &str); 4] = [
    (2, "1234567890"),
    (16, "QWERTYUIOP"),
    (30, "ASDFGHJKL"),
    (44, "ZXCVBNM"),
];

/// Which keys are down, and what they mean in the user's keyboard layout.
pub struct Keyboard {
    pub layout: String,
    machine: StateMachine,
    table: LookupTable,
    state: State,
    pub active: Components,
    /// Turns several keys into one character, such as an accent and a letter.
    compose: Option<(ComposeTable, compose::State)>,
    /// The layout in the format Wayland clients read, and its size.
    pub keymap: Option<(File, u32)>,
}

impl Keyboard {
    /// `layout` is one of XKB's, such as `us` or `de`, with its variant after a `:`.
    pub fn new(layout: &str) -> Self {
        let share = Path::new(arch_fs_root()).join("usr/share");
        let mut context = Context::builder();
        context.clear();
        context.append_path(&share.join("xkeyboard-config-2"));
        let context = context.build();
        let (name, variant) = layout.split_once(':').unwrap_or((layout, ""));
        let group = Group {
            layout: name,
            variant,
        };
        let keymap = context.keymap_from_names(WriteToLog, None, None, Some(&[group]), None);
        let mut compose = context.compose_table_builder();
        compose.file(share.join("X11/locale/en_US.UTF-8/Compose"));
        let compose = compose.build(WriteToLog);
        let builder = keymap.to_builder();
        let machine = builder.build_state_machine();
        let file = || -> std::io::Result<(File, u32)> {
            let text = format!("{}\0", keymap.format());
            let mut file = File::from(memfd_create("keymap", MemfdFlags::CLOEXEC)?);
            file.write_all(text.as_bytes())?;
            Ok((file, text.len() as u32))
        };
        Self {
            layout: layout.into(),
            state: machine.create_state(),
            machine,
            table: builder.build_lookup_table(),
            active: Components::default(),
            compose: compose.map(|table| {
                let state = table.create_state();
                (table, state)
            }),
            keymap: file()
                .inspect_err(|error| log::error!("Failed to share the keymap: {error}"))
                .ok(),
        }
    }

    /// Another layout, with the same locks on and the same keys down.
    pub fn with_layout(&self, layout: &str, down: &[u32]) -> Self {
        let mut new = Self::new(layout);
        for (key, lock) in LOCKS {
            if self.active.mods_locked.contains(lock) {
                new.press(key, true);
                new.press(key, false);
            }
        }
        for key in down {
            new.press(*key, true);
        }
        new
    }

    /// Returns whether that changed the modifiers.
    pub fn press(&mut self, scancode: u32, pressed: bool) -> bool {
        press(
            &self.machine,
            &mut self.state,
            &mut self.active,
            scancode,
            pressed,
        )
    }

    /// The name shortcuts know the key by.
    pub fn name(&self, scancode: u32) -> Option<Key> {
        let key = kbvm::Keycode::from_evdev(scancode);
        let Components { group, mods, .. } = self.active;
        let plain = self.table.lookup(group, mods & ModifierMask::NUM_LOCK, key);
        let name = plain.into_iter().find_map(|it| {
            let symbol = it.keysym();
            let name = symbol.name().unwrap_or_default();
            match name.trim_start_matches("KP_") {
                "BackSpace" => Some(Key::Backspace),
                "Prior" | "Page_Up" => Some(Key::PageUp),
                "Next" | "Page_Down" => Some(Key::PageDown),
                "ISO_Left_Tab" => Some(Key::Tab),
                name => Key::from_name(name)
                    .or_else(|| Key::from_name(symbol.char()?.encode_utf8(&mut [0; 4]))),
            }
        });
        // Layouts without Latin letters, or with digits above other signs, have the same shortcuts.
        name.or_else(|| {
            LETTERS.iter().find_map(|(first, row)| {
                let index = scancode.checked_sub(*first)? as usize;
                Key::from_name(row.get(index..=index)?)
            })
        })
    }

    /// What shortcuts call the key together with those that are held, such as "Super+Shift+Left".
    /// Nothing for those that are only held.
    pub fn shortcut(&self, scancode: u32, with_super: bool) -> Option<String> {
        let named = NAMES.iter().find(|(key, _)| *key == scancode);
        let name = match named {
            Some((_, name)) => name,
            None => self.name(scancode)?.name(),
        };
        let held = self.modifiers();
        let held = [
            (with_super, "Super+"),
            (held.ctrl, "Ctrl+"),
            (held.alt, "Alt+"),
            (held.shift, "Shift+"),
        ];
        let held = held.into_iter().filter(|it| it.0).map(|it| it.1);
        Some(held.chain([name]).collect())
    }

    /// The keys that a shortcut such as "Ctrl+Shift+N" names, or one for modifiers alone.
    pub fn named(&self, keys: &str) -> Option<Vec<u32>> {
        // Agents also write "ctrl+shift+n".
        let capital = |name: &str| {
            let (first, rest) = name.split_at(name.chars().next().map_or(0, char::len_utf8));
            first.to_uppercase() + rest
        };
        let keys: String = keys.split_inclusive('+').map(capital).collect();
        let (held, last) = match keys.strip_suffix('+') {
            Some(held) => (held, "+"),
            None => keys.rsplit_once('+').unwrap_or(("", &keys)),
        };
        let modifier = |name: &str| match name {
            "Ctrl" | "Control" => Some(LEFT_CTRL),
            "Shift" => Some(LEFT_SHIFT),
            "Alt" => Some(LEFT_ALT),
            "Super" | "Meta" => Some(SUPER[0]),
            _ => None,
        };
        let key = modifier(last).or_else(|| {
            let special = NAMES.iter().find(|(_, name)| *name == last);
            let name = Key::from_name(last);
            let found = || (1..=127).find(|it| name.is_some() && self.name(*it) == name);
            special.map(|(key, _)| *key).or_else(found)
        });
        let held = held.split('+').filter(|it| !it.is_empty());
        held.map(modifier).chain([key]).collect()
    }

    /// What pressing the key types in our own apps.
    pub fn text(&mut self, scancode: u32) -> String {
        let key = kbvm::Keycode::from_evdev(scancode);
        let Components { group, mods, .. } = self.active;
        let Modifiers { alt, ctrl, .. } = self.modifiers();
        // These make shortcuts. AltGr isn't one of them.
        if ctrl || alt || mods.contains(ModifierMask::SUPER) {
            return String::new();
        }
        let mut text = String::new();
        for symbol in self.table.lookup(group, mods, key) {
            let composed = self
                .compose
                .as_mut()
                .and_then(|(table, state)| table.feed(state, symbol.keysym()));
            match composed {
                Some(FeedResult::Composed { string, keysym }) => match (string, keysym) {
                    (Some(string), _) => text.push_str(string),
                    (None, symbol) => text.extend(symbol.and_then(|it| it.char())),
                },
                Some(FeedResult::Pending | FeedResult::Aborted) => {}
                None => text.extend(symbol.char()),
            }
        }
        text.replace(char::is_control, "")
    }

    /// The keys that type this character when they are held together, if the layout has it.
    pub fn keys_for(&self, char: char) -> Option<Vec<u32>> {
        match char {
            '\n' => return Some(vec![ENTER]),
            '\t' => return Some(vec![TAB]),
            _ => {}
        }
        let held: [&[u32]; 4] = [&[], &[LEFT_SHIFT], &[ALT_GR], &[LEFT_SHIFT, ALT_GR]];
        held.into_iter().find_map(|held| {
            let (mut state, mut active) = (self.machine.create_state(), Components::default());
            for key in held {
                press(&self.machine, &mut state, &mut active, *key, true);
            }
            let mods = active.mods | self.active.mods_locked;
            let types = |key: &u32| {
                let key = kbvm::Keycode::from_evdev(*key);
                let mut symbols = self.table.lookup(active.group, mods, key).into_iter();
                symbols.any(|it| it.char() == Some(char))
            };
            // All but the number pad.
            let key = (2..=53).chain([57, 86, 89, 124]).find(types)?;
            Some([held, &[key]].concat())
        })
    }

    pub fn repeats(&self, scancode: u32) -> bool {
        self.table.repeats(kbvm::Keycode::from_evdev(scancode))
    }

    pub fn modifiers(&self) -> Modifiers {
        let mods = self.active.mods;
        let ctrl = mods.contains(ModifierMask::CONTROL);
        Modifiers {
            alt: mods.contains(ModifierMask::ALT),
            ctrl,
            shift: mods.contains(ModifierMask::SHIFT),
            mac_cmd: false,
            command: ctrl,
        }
    }
}

fn press(
    machine: &StateMachine,
    state: &mut State,
    active: &mut Components,
    scancode: u32,
    pressed: bool,
) -> bool {
    let direction = if pressed {
        Direction::Down
    } else {
        Direction::Up
    };
    let mut events: Vec<Event> = Vec::new();
    machine.handle_key(
        state,
        &mut events,
        kbvm::Keycode::from_evdev(scancode),
        direction,
    );
    let mut changed = false;
    for event in events {
        changed |= active.apply_event(event);
    }
    changed
}

/// The Linux input event code (`linux/input-event-codes.h`) of an Android key. A real keyboard
/// reports it as `raw`, while `key` depends on the layout chosen in Android. Otherwise that is 0.
pub fn scancode(key: Keycode, raw: i32) -> Option<u32> {
    // Mouse and game buttons have the codes above.
    let raw = u32::try_from(raw).ok().filter(|it| (1..0x100).contains(it));
    let code = match key {
        Keycode::Escape => 1,
        Keycode::Keycode1 => 2,
        Keycode::Keycode2 => 3,
        Keycode::Keycode3 => 4,
        Keycode::Keycode4 => 5,
        Keycode::Keycode5 => 6,
        Keycode::Keycode6 => 7,
        Keycode::Keycode7 => 8,
        Keycode::Keycode8 => 9,
        Keycode::Keycode9 => 10,
        Keycode::Keycode0 => 11,
        Keycode::Minus => 12,
        Keycode::Plus | Keycode::Equals => 13,
        Keycode::Del => 14,
        Keycode::Tab => 15,
        Keycode::Q => 16,
        Keycode::W => 17,
        Keycode::E => 18,
        Keycode::R => 19,
        Keycode::T => 20,
        Keycode::Y => 21,
        Keycode::U => 22,
        Keycode::I => 23,
        Keycode::O => 24,
        Keycode::P => 25,
        Keycode::LeftBracket => 26,
        Keycode::RightBracket => 27,
        Keycode::Enter => 28,
        Keycode::CtrlLeft => 29,
        Keycode::A => 30,
        Keycode::S => 31,
        Keycode::D => 32,
        Keycode::F => 33,
        Keycode::G => 34,
        Keycode::H => 35,
        Keycode::J => 36,
        Keycode::K => 37,
        Keycode::L => 38,
        Keycode::Semicolon => 39,
        Keycode::Apostrophe => 40,
        Keycode::Grave => 41,
        Keycode::ShiftLeft => 42,
        Keycode::Backslash => 43,
        Keycode::Z => 44,
        Keycode::X => 45,
        Keycode::C => 46,
        Keycode::V => 47,
        Keycode::B => 48,
        Keycode::N => 49,
        Keycode::M => 50,
        Keycode::Comma => 51,
        Keycode::Period => 52,
        Keycode::Slash => 53,
        Keycode::ShiftRight => 54,
        Keycode::NumpadMultiply => 55,
        Keycode::AltLeft => 56,
        Keycode::Space => 57,
        Keycode::CapsLock => 58,
        Keycode::F1 => 59,
        Keycode::F2 => 60,
        Keycode::F3 => 61,
        Keycode::F4 => 62,
        Keycode::F5 => 63,
        Keycode::F6 => 64,
        Keycode::F7 => 65,
        Keycode::F8 => 66,
        Keycode::F9 => 67,
        Keycode::F10 => 68,
        Keycode::NumLock => 69,
        Keycode::ScrollLock => 70,
        Keycode::Numpad7 => 71,
        Keycode::Numpad8 => 72,
        Keycode::Numpad9 => 73,
        Keycode::NumpadSubtract => 74,
        Keycode::Numpad4 => 75,
        Keycode::Numpad5 => 76,
        Keycode::Numpad6 => 77,
        Keycode::NumpadAdd => 78,
        Keycode::Numpad1 => 79,
        Keycode::Numpad2 => 80,
        Keycode::Numpad3 => 81,
        Keycode::Numpad0 => 82,
        Keycode::NumpadDot => 83,
        Keycode::ZenkakuHankaku => 85,
        Keycode::F11 => 87,
        Keycode::F12 => 88,
        Keycode::Ro => 89,
        Keycode::Henkan => 92,
        Keycode::KatakanaHiragana => 93,
        Keycode::Muhenkan => 94,
        Keycode::NumpadEnter => 96,
        Keycode::CtrlRight => 97,
        Keycode::NumpadDivide => 98,
        Keycode::Sysrq => 99,
        Keycode::AltRight => 100,
        Keycode::MoveHome => 102,
        Keycode::DpadUp => 103,
        Keycode::PageUp => 104,
        Keycode::DpadLeft => 105,
        Keycode::DpadRight => 106,
        Keycode::MoveEnd => 107,
        Keycode::DpadDown => 108,
        Keycode::PageDown => 109,
        Keycode::Insert => 110,
        Keycode::ForwardDel => 111,
        Keycode::VolumeMute => 113,
        Keycode::VolumeDown => 114,
        Keycode::VolumeUp => 115,
        Keycode::NumpadEquals => 117,
        Keycode::Break => 119,
        Keycode::NumpadComma => 121,
        Keycode::Kana => 122,
        Keycode::Yen => 124,
        Keycode::MetaLeft => 125,
        Keycode::MetaRight => 126,
        Keycode::Menu => 127,
        Keycode::MediaNext => 163,
        Keycode::MediaPlayPause => 164,
        Keycode::MediaPrevious => 165,
        Keycode::MediaStop => 166,
        Keycode::MediaPause => 201,
        Keycode::MediaPlay => 207,
        Keycode::Headsethook => 226,
        _ => raw?,
    };
    Some(raw.unwrap_or(code))
}
