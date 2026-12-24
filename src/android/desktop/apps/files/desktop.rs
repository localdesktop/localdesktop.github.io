//! The icons on the desktop: a folder of the user, shown by the same code as in a window, but
//! without anything around it.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use egui::{vec2, Align2, Area, Color32, Context, Id, Order, Popup, Rect, Sense, Ui};

use super::{
    part,
    tab::{Gate, Tab},
    view::{shade, Layout, MARGIN, TILE, TILE_PICTURE},
    Browser, Command, Linux, Sort, Task, Tools, PLACES,
};
use crate::android::{
    bridges::Bridge,
    desktop::{
        android_apps,
        apps::OurApp,
        entries::Entry,
        settings::Settings,
        shell::{
            icons,
            layout::Chrome,
            theme,
            widgets::{self, floating_card, menu_gap, menu_line, submenu},
            Action, Shared,
        },
        windows::GROUND,
        xdg,
    },
};

/// Phones differ in where they keep screenshots.
const SCREENSHOTS: [&str; 2] = ["Android/Pictures/Screenshots", "Android/DCIM/Screenshots"];
/// Seconds between two letters of one name.
const TYPING: f64 = 1.0;

/// What the settings offer besides the folder that is `chosen`, each with its symbol.
pub fn offers(linux: &Linux, chosen: Option<&Path>) -> Vec<(&'static str, PathBuf)> {
    let is_there = |path: &PathBuf| linux.content(path).is_dir();
    let names = ["Desktop", "Documents", "Downloads", "Pictures"];
    let places = PLACES.iter().filter(|(name, _)| names.contains(name));
    let places = places.map(|(name, symbol)| (*symbol, linux.home.join(name)));
    // The first one is made if it is missing.
    let places = places.filter(|(_, path)| path.ends_with(names[0]) || is_there(path));
    let android = ["Android/Download", screenshots(linux)];
    let android = android.map(|it| ("phone", linux.home.join(it)));
    let android = android
        .into_iter()
        .filter(|(_, path)| linux.is_closed(path) || is_there(path));
    let mut all: Vec<_> = places.chain(android).collect();
    if let Some(chosen) = chosen.filter(|it| !all.iter().any(|(_, path)| path == it)) {
        all.push(("folder", chosen.to_owned()));
    }
    all
}

fn screenshots(linux: &Linux) -> &'static str {
    let is_there = |it: &&str| linux.content(&linux.home.join(it)).is_dir();
    SCREENSHOTS
        .into_iter()
        .find(is_there)
        .unwrap_or(SCREENSHOTS[0])
}

/// Have the files of this folder on the desktop, or none. Android may have to agree first.
pub fn choose(linux: &Linux, folder: Option<&Path>) -> Action {
    let name = folder.map(|it| it.strip_prefix(&linux.home).unwrap_or(it).to_string_lossy());
    let choose = Action::ShowOnDesktop(name.map(Into::into));
    match folder.is_some_and(|it| linux.is_shared(&linux.real(it))) {
        true => Action::Connect(Bridge::Files, Some(Box::new(choose))),
        false => choose,
    }
}

/// See `Action::ShowOnDesktop`.
pub fn show_on_desktop(mut folder: Option<String>, settings: &mut Settings) {
    let Some(linux) = Linux::new() else { return };
    // Before Android agreed there was no way to tell which one this phone has.
    let is_there = |it: &str| linux.content(&linux.home.join(it)).is_dir();
    let is_guess = |it: &str| SCREENSHOTS.contains(&it) && !is_there(it);
    if folder.as_deref().is_some_and(is_guess) {
        folder = Some(screenshots(&linux).into());
    }
    let standard = PLACES[0].0;
    if folder.as_deref() == Some(standard) {
        let _ = linux.create(&linux.content(&linux.home.join(standard)), true);
    }
    xdg::set_desktop(&linux, folder.as_deref().unwrap_or(standard));
    settings.desktop = folder;
}

/// The folder on the desktop, if new files can go there now.
pub fn desktop_folder(linux: &Linux, settings: &Settings) -> Option<PathBuf> {
    let path = linux.home.join(settings.desktop.as_ref()?);
    let is_there = !linux.is_closed(&path) && linux.content(&path).is_dir();
    (is_there && linux.may_change(&path)).then_some(path)
}

/// Whether an app is on the desktop. Nothing if it can't be: Android doesn't take the ids of its
/// own apps as names of files.
pub fn has_icon(settings: &Settings, id: &str) -> Option<bool> {
    if settings.desktop.is_none() || id.starts_with(android_apps::PREFIX) {
        return None;
    }
    let linux = Linux::new()?;
    let path = desktop_folder(&linux, settings)?.join(format!("{id}.desktop"));
    Some(linux.host(&path).symlink_metadata().is_ok())
}

impl Browser {
    /// `folder`: its path from the user's home.
    pub fn for_desktop(ctx: &Context, folder: &str) -> Option<Self> {
        let tools = Tools::new(ctx)?;
        let place = tools.linux.home.join(folder);
        Some(Self {
            is_desktop: true,
            ..Self::with(Tab::at(place, &tools), tools)
        })
    }

    /// The folder may be there again, and Android doesn't tell about everything in its own. It does
    /// say when the user is back: see `bridges::refresh`.
    pub fn look_again(&mut self) {
        self.tabs[self.active].refresh(&self.tools);
    }

    /// Draw them all over `ui`. Returns what the user should know. `focused`: they get the keys.
    pub fn icons(&mut self, ui: &mut Ui, shared: &mut Shared, focused: bool) -> Option<String> {
        self.update(ui, shared);
        if focused && self.dialog.is_none() && !Popup::is_any_open(ui.ctx()) {
            self.keys(ui, shared);
        }
        let room = ui.max_rect();
        let count = ((room.size() - vec2(2.0 * MARGIN, MARGIN)) / TILE).max(vec2(1.0, 1.0));
        let layout = Layout {
            origin: room.min + vec2(MARGIN, MARGIN),
            cell: TILE,
            columns: count.x as usize,
            rows: count.y as usize,
            list: false,
            tall: false,
        };
        let cells = layout.columns * layout.rows;
        let grid = [layout.rows, 1, cells];
        let tab = &mut self.tabs[self.active];
        tab.stale |= std::mem::replace(&mut self.grid, grid) != grid;
        tab.arrange(&self.view, &shared.entries, Some(cells));
        // One that has no place here could never be finished.
        let shown = &tab.shown;
        let has_place = |path: &Path| shown.iter().any(|it| it.path == path);
        if tab.more > 0 {
            tab.renaming.take_if(|it| !has_place(&it.path));
        }

        self.drop = None;
        let takes = self.dialog.is_none();
        self.dragged = shared.drag.take_if(|it| takes && it.window == GROUND);
        if let Some(gate) = self.tab().gate {
            let text = match gate {
                Gate::Connect => "Connect",
                Gate::Restart => "Restart",
            };
            if tile(ui, layout.cell(0), "phone", text) {
                self.open_gate(shared);
            }
        } else if self.tab().listing.is_ok() {
            let response = self.touch(ui, shared, room, &layout);
            self.drop_in(ui, room, &layout);
            for index in 0..self.tab().shown.len() {
                self.file(ui, index, &layout);
            }
            let more = self.tab().more;
            let last = layout.cell(cells - 1);
            if more > 0 && tile(ui, last, "folder", &format!("{more} more")) {
                self.open_window(shared);
            }

            self.band(ui, &layout);
            Popup::context_menu(&response).show(|ui| self.menu(ui, shared));
        }
        self.take();
        shared.drag = shared.drag.take().or(self.dragged.take());

        self.ask(ui.ctx(), shared, room, focused);
        self.thumbnails.update(&self.tools);
        for command in std::mem::take(&mut self.asked) {
            self.act(command, ui, shared);
        }
        self.notice.take().map(|(text, _)| text)
    }

    /// Questions are in the middle of the screen, and what takes a while is at its bottom.
    fn ask(&mut self, ctx: &Context, shared: &mut Shared, room: Rect, focused: bool) {
        if let Some(job) = self.job.as_ref().filter(|it| it.is_slow()) {
            let id = Id::unique("job of the desktop");
            let around = room.shrink(theme::GAP);
            floating_card(ctx, id, around, room.center_bottom(), |ui| job.show(ui));
        }
        if self.dialog.is_none() {
            return;
        }
        let area = Area::new(Id::unique("dialog of the desktop"));
        // Otherwise it is only seen on the screen with the pointer.
        let area = area.order(Order::Foreground).constrain_to(room);
        area.fixed_pos(room.min).show(ctx, |ui| {
            ui.allocate_exact_size(room.size(), Sense::hover());
            let chrome = Chrome {
                focused,
                dragged: false,
                corner: 0,
                left: 0.0,
                right: 0.0,
            };
            self.dialog(&mut part(ui, "all", room), shared, chrome);
        });
    }

    fn open_window(&self, shared: &mut Shared) {
        let open = OurApp::Files(Some(self.tab().place.clone()));
        shared.actions.push(Action::Open(open));
    }

    /// Of the empty ground.
    pub fn desktop_menu(&mut self, ui: &mut Ui, shared: &mut Shared) {
        if self.tab().writable {
            let new = [Command::NewFolder, Command::NewFile, Command::Paste];
            self.menu_of(ui, &new.map(Some));
        }
        self.menu_of(ui, &[Some(Command::SelectAll)]);
        submenu(ui, Some(""), "Sort by", |ui| {
            let sort = &mut shared.settings.desktop_sort;
            for (it, name) in [(Sort::Name, "Name"), (Sort::Modified, "Modified")] {
                let symbol = if *sort == it { "check" } else { "" };
                if menu_line(ui, Some(symbol), name, "") {
                    *sort = it;
                }
            }
        });
        menu_gap(ui);
        if menu_line(ui, Some("folder"), "Open in Files", "") {
            self.open_window(shared);
        }
        self.menu_of(ui, &[Some(Command::Terminal)]);
    }

    /// Put an app there, or take it away again.
    pub fn toggle_app(&mut self, app: &Entry) {
        let path = self.tab().place.join(format!("{}.desktop", app.id));
        let host = self.linux().host(&path);
        if host.symlink_metadata().is_ok() {
            return self.tasks.push_back(Task::Trash(vec![path]));
        }
        let write = || -> io::Result<()> {
            fs::write(&host, fs::read(&app.file)?)?;
            // Other desktops want it to be a program.
            self.linux().own(&host, 0o755)
        };
        match write() {
            Ok(()) => self.made(&path, "add to desktop"),
            Err(_) => self.notice = Some((format!("{}: it didn't work", app.name), 0.0)),
        }
    }

    /// Go to the first name that starts like this.
    pub fn select_by_name(&mut self, ui: &Ui, text: &str) {
        let now = ui.input(|it| it.time);
        let (typed, last) = &mut self.typed;
        if now - std::mem::replace(last, now) > TYPING {
            typed.clear();
        }
        *typed += &text.to_lowercase();
        let tab = &mut self.tabs[self.active];
        let fits = |name: &str| name.to_lowercase().starts_with(typed.as_str());
        let found = tab.shown.iter().find(|it| fits(it.title()));
        if let Some(path) = found.map(|it| it.path.clone()) {
            tab.select_only(&path);
        }
    }
}

/// Something in place of a file. Returns whether it was clicked.
fn tile(ui: &Ui, cell: Rect, symbol: &str, text: &str) -> bool {
    let response = ui.interact(cell.shrink(4.0), ui.scope_id().with(symbol), Sense::click());
    let color = theme::palette(ui.visuals()).text;
    let picture = vec2(TILE_PICTURE, TILE_PICTURE);
    let picture = Align2::CENTER_TOP.align_size_within_rect(picture, cell);
    let picture = picture.translate(vec2(0.0, 12.0));
    widgets::ground(ui, &response, picture, color, false);
    icons::paint(ui, symbol, picture.center(), 40.0, color);
    let at = picture.center_bottom() + vec2(0.0, 7.0);
    let width = cell.width() - 16.0;
    shade(ui, text, at, width);
    widgets::caption(ui, text.into(), color, Color32::TRANSPARENT, at, width);
    response.clicked()
}
