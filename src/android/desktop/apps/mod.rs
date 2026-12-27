//! The apps that come with the desktop. They run in this process, not in Linux.

mod agents;
mod extensions;
pub mod files;
pub mod settings;
mod terminal;

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use egui::{vec2, Color32, Context, Ui, Vec2};

use super::{
    menus::Menu,
    session::quote,
    shell::{layout::Chrome, Shared},
};

/// An interactive shell ends with the code of what ran last in it, which would keep the window.
pub const SHELL: &str = "\"$SHELL\"; true";

pub trait App {
    /// Draw all of the window's content, and react to the user.
    fn ui(&mut self, ui: &mut Ui, shared: &mut Shared, chrome: Chrome);

    fn title(&self) -> String;

    /// Of its window and the title bar. Without one it has a toolbar instead of a title bar.
    fn color(&self) -> Option<Color32> {
        None
    }

    /// Its menus at the top of the screen.
    fn menus(&self, _shared: &Shared) -> Vec<Menu> {
        Vec::new()
    }

    /// The one it shows, to show it again after a restart.
    fn folder(&self) -> Option<PathBuf> {
        None
    }

    /// Its window can close.
    fn is_done(&self) -> bool {
        false
    }

    /// Somebody wants to close its window. If it has to ask the user first, it returns false, and
    /// `is_done` once the answer was yes.
    fn may_close(&mut self) -> bool {
        true
    }

    /// Of a new window's content.
    fn size(&self) -> Vec2 {
        vec2(920.0, 600.0)
    }
}

#[derive(Clone)]
pub enum OurApp {
    /// With a command to run instead of the shell. Its window stays open if that fails.
    Terminal(Option<String>),
    /// In this folder of the Linux system, in that of this file, or in the user's home.
    Files(Option<PathBuf>),
    Settings,
}

impl OurApp {
    pub fn terminal_in(folder: &Path) -> Self {
        let command = format!("cd {}; {SHELL}", quote(folder));
        Self::Terminal(Some(command))
    }

    /// The name of its icon and its `.desktop` file.
    pub fn id(&self) -> &'static str {
        match self {
            Self::Terminal(_) => "terminal",
            Self::Files(_) => "files",
            Self::Settings => "settings",
        }
    }

    /// Nothing without a user in Linux, who has the files.
    pub fn start(self, ctx: &Context) -> Option<Rc<RefCell<dyn App>>> {
        Some(match self {
            Self::Terminal(command) => Rc::new(RefCell::new(terminal::Terminal::new(command))),
            Self::Files(path) => Rc::new(RefCell::new(files::Browser::new(ctx, path)?)),
            Self::Settings => Rc::new(RefCell::new(settings::SettingsPage::default())),
        })
    }
}
