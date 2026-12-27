//! The keys that belong to the desktop, not to apps.

use egui::Modifiers;

use super::{screenshot::Subject, Action, Shell};
use crate::android::desktop::{
    apps::OurApp,
    keys::{ESCAPE, SUPER},
    server::Server,
    settings::Settings,
    windows::{Placement, WindowId},
};

enum Act {
    Do(fn(&mut Shell, &mut Server)),
    /// Goes on as long as a key is held, and back with Shift.
    Switch {
        in_app: bool,
    },
}

/// Something that keys do. Menus show them, and `Settings::shortcuts` has what the user changed,
/// both by its name.
pub struct Shortcut {
    name: &'static str,
    /// With a space between them if there are several. The order is Super, Ctrl, Alt, Shift.
    keys: &'static str,
    act: Act,
}

const fn shortcut(name: &'static str, keys: &'static str, act: Act) -> Shortcut {
    Shortcut { name, keys, act }
}

pub const SHORTCUTS: &[Shortcut] = &[
    shortcut(
        "Applications",
        "Super Super+Space",
        Act::Do(|shell, _| shell.toggle_launcher()),
    ),
    shortcut("All windows", "Super+Tab Super+W", Act::Do(Shell::overview)),
    shortcut("Switch windows", "Alt+Tab", Act::Switch { in_app: false }),
    shortcut(
        "Switch windows of the app",
        "Alt+`",
        Act::Switch { in_app: true },
    ),
    shortcut(
        "Left half",
        "Super+Left",
        Act::Do(|_, server| place(server, Placement::Half { right: false })),
    ),
    shortcut(
        "Right half",
        "Super+Right",
        Act::Do(|_, server| place(server, Placement::Half { right: true })),
    ),
    shortcut(
        "Maximize",
        "Super+Up",
        Act::Do(|_, server| place(server, Placement::Maximized)),
    ),
    shortcut("Restore or minimize", "Super+Down", Act::Do(lower)),
    shortcut(
        "Move to the screen on the left",
        "Super+Shift+Left",
        Act::Do(|_, server| move_to_screen(server, -1)),
    ),
    shortcut(
        "Move to the screen on the right",
        "Super+Shift+Right",
        Act::Do(|_, server| move_to_screen(server, 1)),
    ),
    shortcut(
        "Previous desktop",
        "Super+Ctrl+Left",
        Act::Do(|_, server| server.step_space(-1)),
    ),
    shortcut(
        "Next desktop",
        "Super+Ctrl+Right",
        Act::Do(|_, server| server.step_space(1)),
    ),
    shortcut(
        "Move to the previous desktop",
        "Super+Ctrl+Shift+Left",
        Act::Do(|_, server| move_to_space(server, -1)),
    ),
    shortcut(
        "Move to the next desktop",
        "Super+Ctrl+Shift+Right",
        Act::Do(|_, server| move_to_space(server, 1)),
    ),
    shortcut(
        "Show the desktop",
        "Super+D Super+M",
        Act::Do(Shell::show_desktop),
    ),
    shortcut(
        "Close the window",
        "Super+Q Alt+F4",
        Act::Do(|_, server| {
            if let Some(window) = server.focus {
                server.close(window);
            }
        }),
    ),
    shortcut(
        "Files",
        "Super+E",
        Act::Do(|shell, _| shell.open(OurApp::Files(None))),
    ),
    shortcut(
        "Terminal",
        "Super+T Ctrl+Alt+T",
        Act::Do(|shell, _| shell.open(OurApp::Terminal(None))),
    ),
    shortcut(
        "Settings",
        "Super+I",
        Act::Do(|shell, _| shell.open(OurApp::Settings)),
    ),
    shortcut(
        "Clipboard",
        "Super+V",
        Act::Do(|shell, server| shell.toggle_clipboard(server, true)),
    ),
    shortcut(
        "Screenshot",
        "Print",
        Act::Do(|shell, _| shell.camera.ask(Subject::Screen)),
    ),
    shortcut(
        "Screenshot of a part",
        "Shift+Print",
        Act::Do(|shell, _| shell.camera.ask(Subject::Choice)),
    ),
    shortcut(
        "Screenshot of the window",
        "Alt+Print",
        Act::Do(|shell, _| shell.camera.ask(Subject::Front)),
    ),
    // Space changes the layout everywhere, but Super+Space is the search.
    shortcut(
        "Next keyboard layout",
        "Super+Shift+Space",
        Act::Do(|shell, _| shell.shared.settings.next_layout()),
    ),
];

/// What the mouse does while Super is held: see `Desktop::hold_window`.
pub const WITH_MOUSE: [(&str, &str); 2] = [
    ("Move a window", "Super+drag"),
    ("Resize a window", "Super+right drag"),
];

/// The media keys, and what they are called in MPRIS.
const MEDIA: [(u32, &str); 8] = [
    (163, "Next"),
    (164, "PlayPause"),
    (165, "Previous"),
    (166, "Stop"),
    (200, "Play"),
    (201, "Pause"),
    (207, "Play"),
    // Of a headset.
    (226, "PlayPause"),
];

/// Whether apps can do without these keys, because they type nothing.
pub fn is_free(keys: &str) -> bool {
    let key = keys.rsplit('+').next().unwrap_or(keys);
    let is_function = key.strip_prefix('F').is_some_and(|it| !it.is_empty());
    let held = ["Super", "Ctrl+", "Alt+"]
        .iter()
        .any(|it| keys.contains(it));
    held || is_function || key == "Print"
}

impl Settings {
    /// The names and keys of all shortcuts: those of `SHORTCUTS`, then the user's own.
    pub fn all_shortcuts(&self) -> impl Iterator<Item = (&str, &str)> {
        let ours = SHORTCUTS.iter().map(|it| {
            let keys = self.shortcuts.get(it.name);
            (it.name, keys.map_or(it.keys, |it| it))
        });
        let own = self.own_shortcuts.iter();
        ours.chain(own.map(|it| (&*it.name, &*it.keys)))
    }

    /// Which of them has these keys.
    pub fn shortcut_with(&self, keys: &str) -> Option<usize> {
        let mut all = self.all_shortcuts();
        all.position(|(_, all)| all.split(' ').any(|it| it == keys))
    }

    /// The keys that menus show for the shortcut with this name.
    pub fn keys_of(&self, name: &str) -> &str {
        let shortcut = self.all_shortcuts().find(|it| it.0 == name);
        let keys = shortcut.map_or("", |it| it.1);
        keys.split(' ').next().unwrap_or(keys)
    }

    /// Give these keys, or none, to one of all shortcuts, and take them from the one that has them.
    pub fn set_shortcut(&mut self, index: usize, keys: &str) {
        let had = self.shortcut_with(keys).filter(|it| *it != index);
        let rest = had.and_then(|it| self.all_shortcuts().nth(it));
        let rest = rest.map(|(_, all)| {
            let rest: Vec<_> = all.split(' ').filter(|it| *it != keys).collect();
            rest.join(" ")
        });
        let changes = had.zip(rest).into_iter().chain([(index, keys.into())]);
        for (index, keys) in changes {
            match SHORTCUTS.get(index) {
                Some(it) => drop(self.shortcuts.insert(it.name.into(), keys)),
                None => self.own_shortcuts[index - SHORTCUTS.len()].keys = keys,
            }
        }
    }

    /// Back to the keys of `SHORTCUTS`. The user's own shortcuts stay, unless they have the same.
    pub fn reset_shortcuts(&mut self) {
        self.shortcuts.clear();
        for index in SHORTCUTS.len()..self.all_shortcuts().count() {
            let own = &self.own_shortcuts[index - SHORTCUTS.len()].keys;
            if self.shortcut_with(own) != Some(index) {
                self.set_shortcut(index, "");
            }
        }
    }
}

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
        if screen != server.screen(self.menus_on).id {
            // The next one opens on this screen.
            egui::Popup::close_all(&self.ctx);
        }
        if self.launcher.open && screen != server.screen(self.launcher.screen).id {
            self.launcher.open = false;
            server.stale_layout = true;
        }
    }

    /// Returns whether this key belongs to a shortcut of the desktop. The release of a key whose
    /// press did isn't asked for.
    pub fn shortcut(&mut self, server: &mut Server, scancode: u32, pressed: bool) -> bool {
        let is_super = SUPER.contains(&scancode);
        let alone = std::mem::replace(&mut self.shortcuts.super_alone, is_super && pressed);
        let with_super = server.seat.holds_super();
        let keyboard = &server.seat.keyboard;
        let keys = match pressed {
            // It may be held for another key.
            _ if is_super => (!pressed && alone).then(|| "Super".to_string()),
            true => keyboard.shortcut(scancode, with_super),
            false => None,
        };
        if self.shared.records && self.takes_keys(server) {
            self.shared.recorded = keys.or(self.shared.recorded.take());
            self.repaint();
            return pressed || is_super;
        }
        let Modifiers { ctrl, alt, .. } = keyboard.modifiers();
        let is_over = !(pressed || ctrl || alt || with_super);
        if is_over || pressed && scancode == ESCAPE {
            if let Some(window) = self.switcher.finish() {
                if is_over {
                    server.raise(window);
                }
                server.stale_layout = true;
                return true;
            }
        }
        let media = MEDIA.iter().find(|it| pressed && it.0 == scancode);
        if media.is_some_and(|(_, method)| self.notices.bus.players.control(method)) {
            return true;
        }
        let Some(keys) = keys else {
            // Apps never get a key while Super is held, or some would type it.
            return is_super || pressed && with_super;
        };
        let settings = &self.shared.settings;
        let forward = keys.replace("Shift+", "");
        let found = settings.shortcut_with(&keys).map(|it| (it, false));
        let found = found.or_else(|| {
            let switches = |it: &Shortcut| matches!(it.act, Act::Switch { .. });
            let index = settings.shortcut_with(&forward)?;
            let switches = SHORTCUTS.get(index).is_some_and(switches);
            switches.then_some((index, true))
        });
        let Some((index, back)) = found else {
            return with_super || is_super;
        };
        server.stale_layout = true;
        match SHORTCUTS.get(index).map(|it| &it.act) {
            Some(Act::Do(act)) => act(self, server),
            Some(Act::Switch { in_app }) => {
                server.close_popups(None);
                self.launcher.open = false;
                let entries = &self.shared.entries;
                self.switcher.step(server, entries, *in_app, back);
            }
            None => {
                let own = &settings.own_shortcuts[index - SHORTCUTS.len()];
                let action = match &own.app {
                    Some(id) => self.shared.entries.get(id).map(|it| it.start(None)),
                    None => Some(Action::Run(own.name.clone())),
                };
                self.shared.actions.extend(action);
            }
        }
        true
    }

    fn open(&mut self, app: OurApp) {
        self.shared.actions.push(Action::Open(app));
    }

    fn toggle_launcher(&mut self) {
        egui::Popup::close_all(&self.ctx);
        self.switcher.open = false;
        self.launcher.open = !self.launcher.open;
    }

    /// Show all windows, or leave that.
    pub fn overview(&mut self, server: &mut Server) {
        egui::Popup::close_all(&self.ctx);
        server.close_popups(None);
        self.launcher.open = false;
        self.switcher.open = !self.switcher.open;
        server.stale_layout = true;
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

fn place(server: &mut Server, placement: Placement) {
    let window = server.focused_window().filter(|it| it.is_resizable());
    if let Some(id) = window.map(|it| it.id) {
        server.place(id, placement);
    }
}

fn lower(_: &mut Shell, server: &mut Server) {
    match server.focused_window().map(|it| (it.id, it.placement)) {
        Some((id, Placement::Floating)) => server.minimize(id),
        Some((id, now)) => server.unplace(id, now),
        None => {}
    }
}

fn move_to_screen(server: &mut Server, by: isize) {
    let Some(window) = server.focused_window() else {
        return;
    };
    let (id, screens) = (window.id, &server.screens);
    let at = screens.iter().position(|it| it.id == window.screen);
    let to = at.and_then(|it| screens.get(it.checked_add_signed(by)?));
    if let Some(to) = to.map(|it| (it.id, it.space)) {
        server.move_to(id, to);
        server.raise(id);
    }
}

fn move_to_space(server: &mut Server, by: isize) {
    let Some(window) = server.focused_window() else {
        return;
    };
    let (id, screen) = (window.id, server.screen(window.screen));
    if let Some(space) = server.next_space(screen, by) {
        server.move_to(id, (screen.id, space));
        server.raise(id);
    }
}
