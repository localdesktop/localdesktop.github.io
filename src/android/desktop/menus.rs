//! What is in the menus at the top of the screen. They belong to the app in front.

use super::dbus::menus::Remote;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Menu {
    pub title: String,
    pub items: Vec<Item>,
    /// How the Linux app it comes from knows it.
    pub remote: Option<Remote>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Line,
    Menu(Menu),
    Command(Command),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Command {
    pub title: String,
    /// They do the same, such as "Ctrl+Shift+N".
    pub keys: String,
    pub disabled: bool,
    pub checked: bool,
    /// How the Linux app it comes from knows it. Without it, choosing it presses `keys`.
    pub remote: Option<Remote>,
}

/// From titles and keys. An empty title is a line.
pub fn menu(title: &str, commands: &[(&str, &str)]) -> Menu {
    let item = |(title, keys): &(&str, &str)| {
        if title.is_empty() {
            return Item::Line;
        }
        Item::Command(Command {
            title: (*title).into(),
            keys: (*keys).into(),
            ..Command::default()
        })
    };
    Menu {
        title: title.into(),
        items: commands.iter().map(item).collect(),
        remote: None,
    }
}

/// For apps that don't tell theirs. Nearly all know these keys.
pub fn usual(is_terminal: bool) -> Vec<Menu> {
    if is_terminal {
        return vec![edit_in_terminal()];
    }
    let edit = [
        ("Undo", "Ctrl+Z"),
        ("Redo", "Ctrl+Shift+Z"),
        ("", ""),
        ("Cut", "Ctrl+X"),
        ("Copy", "Ctrl+C"),
        ("Paste", "Ctrl+V"),
        ("", ""),
        ("Select all", "Ctrl+A"),
        ("Find", "Ctrl+F"),
    ];
    vec![menu("Edit", &edit), zoom()]
}

pub fn edit_in_terminal() -> Menu {
    let edit = [
        ("Copy", "Ctrl+Shift+C"),
        ("Paste", "Ctrl+Shift+V"),
        ("", ""),
        ("Find", "Ctrl+Shift+F"),
    ];
    menu("Edit", &edit)
}

pub fn zoom() -> Menu {
    let view = [
        ("Zoom in", "Ctrl++"),
        ("Zoom out", "Ctrl+-"),
        ("Actual size", "Ctrl+0"),
    ];
    menu("View", &view)
}
