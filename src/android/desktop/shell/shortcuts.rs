//! The keys that belong to the desktop, not to apps.

use egui::Key;

use super::{Action, Shell};
use crate::android::desktop::{
    apps::OurApp,
    server::Server,
    windows::{Placement, WindowId},
};

/// `KEY_LEFTMETA` and `KEY_RIGHTMETA`.
const SUPER: [u32; 2] = [125, 126];

/// The keys, and what they do: see `Shell::shortcut`.
pub const SHORTCUTS: &[(&str, &str)] = &[
    ("Super", "Applications"),
    ("Super+Tab", "All windows"),
    ("Alt+Tab", "Switch windows"),
    ("Super+Left", "Left half"),
    ("Super+Right", "Right half"),
    ("Super+Up", "Maximize"),
    ("Super+Down", "Restore or minimize"),
    ("Super+Shift+Left", "Move to the screen on the left"),
    ("Super+Shift+Right", "Move to the screen on the right"),
    ("Super+Ctrl+Left", "Previous desktop"),
    ("Super+Ctrl+Right", "Next desktop"),
    ("Super+Ctrl+Shift+Left", "Move to the previous desktop"),
    ("Super+Ctrl+Shift+Right", "Move to the next desktop"),
    ("Super+D", "Show the desktop"),
    ("Super+Q", "Close the window"),
    ("Super+E", "Files"),
    ("Super+T", "Terminal"),
    ("Super+I", "Settings"),
    ("Super+V", "Clipboard"),
];

#[derive(Default)]
pub struct Shortcuts {
    /// Super was pressed, and nothing else since.
    super_alone: bool,
    /// Minimized to show the desktop.
    put_away: Vec<WindowId>,
}

impl Shell {
    /// The pointer pressed something, anywhere.
    pub fn press(&mut self, server: &mut Server) {
        self.shortcuts.super_alone = false;
        let screen = server.pointer_screen().id;
        if screen != self.menus_on {
            // The next one opens on this screen.
            egui::Popup::close_all(&self.ctx);
        }
        if self.launcher.open && screen != self.launcher.screen {
            self.launcher.open = false;
            server.stale_layout = true;
        }
    }

    /// Returns whether this key belongs to a shortcut of the desktop. The release of a key whose
    /// press did isn't asked for.
    pub fn shortcut(
        &mut self,
        server: &mut Server,
        scancode: u32,
        name: Option<Key>,
        pressed: bool,
    ) -> bool {
        let is_super = SUPER.contains(&scancode);
        let alone = std::mem::replace(&mut self.shortcuts.super_alone, is_super && pressed);
        if is_super {
            if !pressed && alone {
                egui::Popup::close_all(&self.ctx);
                self.switcher.open = false;
                self.launcher.open = !self.launcher.open;
                server.stale_layout = true;
            }
            return true;
        }
        let modifiers = server.seat.keyboard.modifiers();
        if !pressed {
            let chosen = (!modifiers.alt).then(|| self.switcher.finish()).flatten();
            chosen.inspect(|window| server.raise(*window));
            return chosen.is_some();
        }
        let Some(key) = name else {
            return false;
        };
        let with_super = server.seat.keys.iter().any(|it| SUPER.contains(it));
        if with_super {
            self.super_shortcut(server, key);
        } else if modifiers.alt && key == Key::Tab {
            server.close_popups(None);
            self.switcher.step(server, modifiers.shift);
        } else if modifiers.alt && key == Key::F4 {
            self.close_window(server);
        } else if modifiers.alt && modifiers.ctrl && key == Key::T {
            self.shared
                .actions
                .push(Action::Open(OurApp::Terminal(None)));
        } else if key == Key::Escape && self.switcher.finish().is_some() {
        } else {
            return false;
        }
        server.stale_layout = true;
        true
    }

    /// Apps never get a key while Super is held, or some would type it.
    fn super_shortcut(&mut self, server: &mut Server, key: Key) {
        let sideways = match key {
            Key::ArrowLeft => -1,
            Key::ArrowRight => 1,
            _ => 0,
        };
        let modifiers = server.seat.keyboard.modifiers();
        if sideways != 0 && (modifiers.ctrl || modifiers.shift) {
            if !modifiers.shift {
                return server.step_space(sideways);
            }
            let Some(window) = server.focused_window() else {
                return;
            };
            let (id, screen) = (window.id, server.screen(window.screen));
            let to = if modifiers.ctrl {
                let space = server.next_space(screen, sideways);
                space.map(|it| (screen.id, it))
            } else {
                let at = server.screens.iter().position(|it| it.id == screen.id);
                let to = at.and_then(|it| server.screens.get(it.checked_add_signed(sideways)?));
                to.map(|it| (it.id, it.space))
            };
            if let Some(to) = to {
                server.move_to(id, to);
                server.raise(id);
            }
            return;
        }
        let place = match key {
            Key::ArrowLeft => Some(Placement::Half { right: false }),
            Key::ArrowRight => Some(Placement::Half { right: true }),
            Key::ArrowUp => Some(Placement::Maximized),
            _ => None,
        };
        let window = server.focused_window();
        let window = window.map(|it| (it.id, it.placement, it.is_resizable()));
        match (key, window) {
            (Key::Tab | Key::W, _) => self.overview(server),
            (Key::D | Key::M, _) => self.show_desktop(server),
            (Key::Q, _) => self.close_window(server),
            (Key::E, _) => self.shared.actions.push(Action::Open(OurApp::Files(None))),
            (Key::T, _) => self
                .shared
                .actions
                .push(Action::Open(OurApp::Terminal(None))),
            (Key::I, _) => self.shared.actions.push(Action::Open(OurApp::Settings)),
            (Key::V, _) => self.toggle_clipboard(server, true),
            (Key::ArrowDown, Some((id, Placement::Floating, _))) => server.minimize(id),
            (Key::ArrowDown, Some((id, now, _))) => server.unplace(id, now),
            (_, Some((id, _, true))) => {
                if let Some(placement) = place {
                    server.place(id, placement);
                }
            }
            _ => {}
        }
    }

    /// Show all windows, or leave that.
    pub fn overview(&mut self, server: &mut Server) {
        server.close_popups(None);
        self.launcher.open = false;
        self.switcher.open = !self.switcher.open;
        server.stale_layout = true;
    }

    fn close_window(&mut self, server: &mut Server) {
        if let Some(window) = server.focus {
            server.close(window);
        }
    }

    /// Put all windows away, or bring them back.
    fn show_desktop(&mut self, server: &mut Server) {
        let shown = server.windows.iter().filter(|it| it.is_shown(server));
        let shown: Vec<_> = shown.map(|it| it.id).collect();
        for id in &shown {
            server.minimize(*id);
        }
        let back = std::mem::replace(&mut self.shortcuts.put_away, shown);
        if self.shortcuts.put_away.is_empty() {
            back.into_iter().for_each(|id| server.raise(id));
        }
    }
}
