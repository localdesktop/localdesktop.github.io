//! Installs, updates and removes programs.

use std::{
    collections::HashMap,
    fs,
    sync::{mpsc::Receiver, Arc},
    time::SystemTime,
};

use egui::{vec2, Align, Align2, Id, Layout, Popup, Rect, ScrollArea, Sense, Ui, UiBuilder};

use super::{on_thread, receive, title, value};
use crate::android::{
    desktop::{
        apps::files::{self, words},
        entries::Entry,
        pictures,
        shell::{
            icons,
            layout::Chrome,
            theme,
            widgets::{self, icon_button, primary_button},
            Shared,
        },
        system::{self, Network},
    },
    proot::{
        apps::{self, App, Job, Queue, APPS},
        packages::{self, Installed, Package, Updates},
        setup::{is_needed, package_records},
    },
};

const ROW: f32 = 52.0;
const PICTURE: f32 = 32.0;
/// Of the packages that a search finds in the repositories.
const MOST: usize = 60;

#[derive(Default)]
pub struct Apps {
    search: String,
    /// By the names of the packages.
    installed: Option<HashMap<String, Installed>>,
    reads: Option<Receiver<HashMap<String, Installed>>>,
    /// After how many jobs, and when the records had changed last.
    read: (usize, Option<SystemTime>),
    /// What the repositories have, once somebody searches.
    available: Option<Vec<Package>>,
    lists: Option<Receiver<Vec<Package>>>,
    /// Nothing inside if the servers didn't answer.
    updates: Option<Option<Updates>>,
    asks: Option<Receiver<Option<Updates>>>,
    /// How many jobs have ended, since the first look at them.
    ended: Option<usize>,
    /// The id of an app to ask about.
    pub removes: Option<String>,
    question: Option<Question>,
}

/// Whether to remove a package.
struct Question {
    package: String,
    name: String,
    text: String,
    may_go: bool,
    asks: Option<Receiver<Option<Vec<String>>>>,
}

struct Row {
    package: String,
    name: String,
    about: String,
    /// In bytes.
    download: u64,
}

/// The second line of a row.
enum Line<'a> {
    About(&'a str),
    /// With the part of it that is done.
    Doing(&'a str, f32),
    Failed(&'a str),
}

impl From<&App> for Row {
    fn from(app: &App) -> Self {
        Self {
            package: app.id.into(),
            name: app.name.into(),
            about: app.about.into(),
            download: app.download as u64 * 1_000_000,
        }
    }
}

impl Apps {
    /// Returns whether it is scrolled.
    pub fn ui(&mut self, ui: &mut Ui, shared: &mut Shared) -> bool {
        let queue = Queue::show(ui.ctx());
        self.follow(ui, shared, &queue);
        let id = Id::unique("search apps");
        widgets::search_field(ui, id, &mut self.search, ui.available_width());
        ui.add_space(6.0);
        let area = ScrollArea::vertical().auto_shrink(false);
        let shown = area.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            let words = self.search.to_lowercase();
            let words: Vec<_> = words.split_whitespace().collect();
            if words.is_empty() {
                widgets::card(ui, |ui| self.updates(ui, &queue));
                for (group, apps) in APPS {
                    title(ui, group);
                    self.card(ui, shared, &queue, apps.iter().map(Row::from).collect());
                }
                title(ui, "Other apps");
                self.card(ui, shared, &queue, self.others(shared));
            } else {
                let rows = self.found(shared, &words);
                let is_empty = rows.is_empty();
                self.card(ui, shared, &queue, rows);
                if self.available.is_none() {
                    ui.weak("Searching");
                } else if is_empty {
                    ui.weak("Nothing found");
                }
            }
            ui.add_space(8.0);
        });
        shown.state.clamped_offset().y > 0.0
    }

    /// Find out what is there, and what changed.
    fn follow(&mut self, ui: &Ui, shared: &mut Shared, queue: &Queue) {
        let is_idle = queue.jobs.is_empty();
        let ended = queue.ended.len();
        if self.ended.is_none() && is_idle {
            let network = system::state().map(|it| it.network);
            if matches!(network, Some(Network::Wifi | Network::Cable)) {
                self.look(ui);
            }
        }
        let new = &queue.ended[self.ended.unwrap_or(ended)..];
        for (job, _) in new.iter().filter(|it| it.1.is_ok()) {
            if let (false, Some(Some(updates))) = (matches!(job, Job::Remove(_)), &mut self.updates)
            {
                let is_other = |it: &&str| *job != Job::Install(it.to_string());
                updates.aur.retain(is_other);
                (updates.count, updates.download) = (updates.aur.len(), 0);
            }
            // Until the records are read again.
            match (job, &mut self.installed) {
                (Job::Remove(id), Some(installed)) => drop(installed.remove(id)),
                (Job::Install(id), Some(installed)) => {
                    installed.entry(id.clone()).or_default();
                }
                _ => {}
            }
        }
        self.ended = Some(ended);
        if let Some(updates) = receive(&mut self.asks) {
            self.updates = Some(updates);
        }

        // During a job the records change all the time.
        let changed = fs::metadata(package_records()).and_then(|it| it.modified());
        let state = (ended, changed.ok().filter(|_| is_idle));
        if self.reads.is_none() && (self.installed.is_none() || self.read != state) {
            self.read = state;
            self.reads = Some(on_thread(ui.ctx(), packages::installed));
        }
        if let Some(installed) = receive(&mut self.reads) {
            self.installed = Some(installed);
            shared.entries.refresh(ui.ctx());
        }
        if !self.search.is_empty() && self.available.is_none() && self.lists.is_none() {
            self.lists = Some(on_thread(ui.ctx(), packages::available));
        }
        if let Some(available) = receive(&mut self.lists) {
            self.available = Some(available);
        }

        if let (Some(installed), Some(app)) = (&self.installed, &self.removes) {
            let owner = installed.iter().find(|it| it.1.entries.contains(app));
            let name = shared.entries.get(app).map(|it| it.name.clone());
            let wish = owner.map(|it| it.0.clone()).zip(name);
            self.removes = None;
            if let Some((package, name)) = wish {
                self.ask(ui, package, name);
            }
        }
    }

    fn look(&mut self, ui: &Ui) {
        self.updates = None;
        self.asks = Some(on_thread(ui.ctx(), packages::updates));
    }

    /// The app that a package brings. Of several, such as those of LibreOffice, the one for all.
    fn entry<'a>(&self, shared: &'a Shared, package: &str) -> Option<&'a Arc<Entry>> {
        let entries = &self.installed.as_ref()?.get(package)?.entries;
        let entries = entries.iter().filter_map(|it| shared.entries.get(it));
        entries.min_by_key(|it| it.name.len())
    }

    /// What is installed and isn't in our list.
    fn others(&self, shared: &Shared) -> Vec<Row> {
        let installed = self.installed.iter().flatten();
        let others = installed.filter(|it| !apps::all().any(|app| app.id == it.0));
        let rows = others.filter_map(|(package, it)| {
            Some(Row {
                name: self.entry(shared, package)?.name.clone(),
                about: it.about.clone(),
                package: package.clone(),
                download: 0,
            })
        });
        let mut rows: Vec<_> = rows.collect();
        rows.sort_by_key(|it| it.name.to_lowercase());
        rows
    }

    /// First the apps that we know.
    fn found(&self, shared: &Shared, words: &[&str]) -> Vec<Row> {
        let mut rows: Vec<_> = apps::all().map(Row::from).collect();
        rows.extend(self.others(shared));
        let known: Vec<_> = rows.iter().map(|it| it.package.clone()).collect();
        rows.retain(|it| {
            let text = format!("{} {} {}", it.name, it.about, it.package).to_lowercase();
            words.iter().all(|it| text.contains(it))
        });
        let packages = self.available.iter().flatten();
        let new = packages.filter(|it| !known.contains(&it.name));
        let ranked = new.filter_map(|it| Some((it.rank(words)?, it)));
        let mut ranked: Vec<_> = ranked.collect();
        ranked.sort_by_key(|it| it.0);
        rows.extend(ranked.into_iter().take(MOST).map(|(_, it)| Row {
            package: it.name.clone(),
            name: it.name.clone(),
            about: it.about.clone(),
            download: it.download,
        }));
        rows
    }

    fn updates(&mut self, ui: &mut Ui, queue: &Queue) {
        let picture = |ui: &Ui, rect: Rect| {
            let color = theme::palette(ui.visuals()).link;
            icons::paint(ui, "download", rect.center(), 22.0, color);
        };
        let job = Job::Update;
        if let Some(progress) = progress(queue, &job) {
            return row(ui, "Updates", progress, picture, |ui| stop(ui, queue, &job));
        }
        let size;
        let failure = queue.failure(&job).map(|it| Line::Failed(it));
        let (name, line, offer): (_, _, &str) = match &self.updates {
            _ if self.asks.is_some() => ("Updates".into(), Line::About("Looking for updates"), ""),
            None => ("Updates".into(), Line::About(""), "Look for updates"),
            Some(None) => {
                let line = Line::Failed("Check the internet connection");
                ("Updates".into(), line, "Try again")
            }
            Some(Some(updates)) if updates.count == 0 => {
                ("Everything is up to date".into(), Line::About(""), "")
            }
            Some(Some(updates)) => {
                let name = words::count(updates.count, "update", "updates");
                size = words::size(updates.download);
                let about = if updates.download > 0 { &*size } else { "" };
                (name, failure.unwrap_or(Line::About(about)), "Update all")
            }
        };
        let mut clicked = false;
        row(ui, &name, line, picture, |ui| match offer {
            "" => {}
            "Update all" => clicked = primary_button(ui, offer).clicked(),
            _ => clicked = ui.button(offer).clicked(),
        });
        match &self.updates {
            _ if !clicked => {}
            Some(Some(updates)) => {
                apps::add(job);
                let aur = updates.aur.iter();
                aur.for_each(|it| apps::add(Job::Install(it.to_string())));
            }
            _ => self.look(ui),
        }
    }

    fn card(&mut self, ui: &mut Ui, shared: &mut Shared, queue: &Queue, rows: Vec<Row>) {
        if rows.is_empty() {
            return;
        }
        let mut removes = None;
        widgets::card(ui, |ui| {
            for it in rows {
                if self.app(ui, shared, queue, &it) {
                    removes = Some(it);
                }
            }
        });
        if let Some(it) = removes {
            self.ask(ui, it.package, it.name);
        }
    }

    /// Returns whether to remove it.
    fn app(&self, ui: &mut Ui, shared: &mut Shared, queue: &Queue, it: &Row) -> bool {
        let entry = self.entry(shared, &it.package).cloned();
        let install = Job::Install(it.package.clone());
        let jobs = [&install, &Job::Remove(it.package.clone())];
        let picture = |ui: &Ui, rect: Rect| {
            let icon = entry.as_ref().map(|it| &*it.icon);
            pictures::paint(ui.painter(), icon.as_slice(), &it.name, rect);
        };
        let running = jobs.iter().find_map(|it| Some((*it, progress(queue, it)?)));
        if let Some((job, progress)) = running {
            row(ui, &it.name, progress, picture, |ui| stop(ui, queue, job));
            return false;
        }
        let failure = jobs.iter().find_map(|it| queue.failure(it));
        let line = failure.map_or(Line::About(&it.about), |it| Line::Failed(it));
        let mut removes = false;
        row(ui, &it.name, line, picture, |ui| {
            let Some(installed) = &self.installed else {
                return;
            };
            if !installed.contains_key(&it.package) {
                if ui.button("Install").clicked() {
                    apps::add(install.clone());
                }
                return value(ui, &words::size(it.download));
            }
            if !is_needed(&it.package) {
                let more = icon_button(ui, "more", "More");
                Popup::menu(&more).show(|ui| removes = widgets::menu_item(ui, "Remove"));
            }
            match &entry {
                Some(entry) if ui.button("Open").clicked() => {
                    shared.actions.push(entry.start(None));
                }
                Some(_) => {}
                None => value(ui, "Installed"),
            }
        });
        removes
    }

    fn ask(&mut self, ui: &Ui, package: String, name: String) {
        let asked = package.clone();
        let asks = on_thread(ui.ctx(), move || packages::goes_with(&asked));
        self.question = Some(Question {
            text: format!("Remove {name}?"),
            package,
            name,
            may_go: false,
            asks: Some(asks),
        });
    }

    /// In a dialog, if there is one.
    pub fn question(&mut self, ui: &mut Ui, shared: &Shared, chrome: &Chrome) {
        let Some(mut question) = self.question.take() else {
            return;
        };
        if let Some(goes) = receive(&mut question.asks) {
            question.may_go = goes.is_some();
            question.text = match goes {
                Some(goes) => self.consequence(shared, &question.name, &goes),
                None => format!("The desktop needs {}", question.name),
            };
        }
        let mut ui = chrome.dialog(ui, vec2(360.0, files::QUESTION.1));
        // It has its place before it works, or a finger on its way to "Cancel" would hit it.
        let can_go = question.may_go || question.asks.is_some();
        let yes = if can_go { "Remove" } else { "" };
        match files::confirm(&mut ui, &question.text, yes, chrome.focused) {
            Some(false) => {}
            Some(true) if question.may_go => apps::add(Job::Remove(question.package)),
            _ => self.question = Some(question),
        }
    }

    fn consequence(&self, shared: &Shared, name: &str, goes: &[String]) -> String {
        let apps = goes.iter().filter_map(|it| self.entry(shared, it));
        let mut all: Vec<_> = apps.map(|it| it.name.clone()).take(2).collect();
        let rest = words::count(goes.len() - all.len(), "package", "packages");
        match (goes.len() - all.len(), all.is_empty()) {
            (0, _) => {}
            (_, true) => all.push(format!("{rest} only it uses")),
            _ => all.push(rest),
        }
        let last = all.pop().map(|it| format!(" and {it}")).unwrap_or_default();
        let others: String = all.iter().map(|it| format!(", {it}")).collect();
        format!("Remove {name}{others}{last}? Your files stay.")
    }
}

fn progress<'a>(queue: &'a Queue, job: &Job) -> Option<Line<'a>> {
    match queue.jobs.iter().position(|it| it == job)? {
        0 => Some(Line::Doing(&queue.status, queue.part)),
        _ => Some(Line::About("Waiting")),
    }
}

fn stop(ui: &mut Ui, queue: &Queue, job: &Job) {
    if queue.can_stop(job) && icon_button(ui, "close", "Cancel").clicked() {
        apps::stop(job);
    }
}

/// Like `widgets::row`, with a picture and a second line of text, and with a bar if a part is done.
fn row(
    ui: &mut Ui,
    name: &str,
    line: Line,
    picture: impl FnOnce(&Ui, Rect),
    add: impl FnOnce(&mut Ui),
) {
    let size = vec2(ui.available_width(), ROW);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    if rect.top() > ui.max_rect().top() {
        let line = ui.visuals().window_stroke;
        ui.painter().hline(rect.x_range(), rect.top(), line);
    }
    if !ui.is_rect_visible(rect) {
        return;
    }
    let layout = Layout::right_to_left(Align::Center);
    let right = UiBuilder::new().id_salt(response.id).max_rect(rect);
    let mut right = ui.new_child(right.layout(layout));
    add(&mut right);
    let at = rect.left_center() + vec2(PICTURE / 2.0, 0.0);
    picture(ui, Rect::from_center_size(at, vec2(PICTURE, PICTURE)));

    let palette = theme::palette(ui.visuals());
    let room = rect.with_min_x(rect.left() + PICTURE + 12.0);
    let room = room.with_max_x(right.min_rect().left() - 8.0);
    let (text, part, color) = match line {
        Line::About(text) => (text, 0.0, palette.muted),
        Line::Doing(text, part) => (text, part, palette.muted),
        Line::Failed(text) => (text, 0.0, ui.visuals().error_fg_color),
    };
    let (mut upper, lower) = room
        .shrink2(vec2(0.0, 7.0))
        .split_top_bottom_at_fraction(0.52);
    if text.is_empty() {
        upper = room;
    }
    let left = Align2::LEFT_CENTER;
    widgets::text(ui, upper, left, name, theme::font(), palette.text);
    widgets::text(ui, lower, left, text, theme::small_font(), color);
    if part > 0.0 {
        let bar = room
            .with_min_y(rect.bottom() - 4.0)
            .with_max_y(rect.bottom() - 1.0);
        let done = bar.with_max_x(bar.left() + bar.width() * part.min(1.0));
        ui.painter().rect_filled(bar, 1.5, palette.line);
        ui.painter().rect_filled(done, 1.5, palette.accent);
    }
}
