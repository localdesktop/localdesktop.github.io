//! The page about search in Settings: what was added to it, and what there is to add.

use egui::{Button, Label, Margin, RichText, TextEdit, Ui};

use super::{
    settings::{title, value},
    OurApp,
};
use crate::android::desktop::{
    apps::files::{words::size, Linux},
    search::{
        extension::{Extension, Extensions, FOLDER},
        store::{self, by, Offer, DATA, PROGRAM},
    },
    session::quote,
    shell::{
        phone, theme,
        widgets::{self, icon_button},
        Action, Shared,
    },
};

#[derive(Default)]
pub struct ExtensionsPage {
    extensions: Extensions,
    /// The id of the one there is more to see about.
    open: String,
    address: String,
}

impl ExtensionsPage {
    pub fn show(&mut self, ui: &mut Ui, shared: &mut Shared) {
        if self.extensions.refresh(&shared.settings) {
            store::refresh(ui.ctx());
        }
        let offers = store::offers();
        widgets::card(ui, |ui| {
            for it in &self.extensions.all {
                let offer = offers.iter().find(|offer| offer.id == it.id);
                extension(ui, shared, it, offer, &mut self.open);
            }
        });
        let new = |it: &&Offer| self.extensions.get(&it.id).is_none();
        let new: Vec<_> = offers.iter().filter(new).collect();
        if !new.is_empty() {
            title(ui, "Store");
            widgets::card(ui, |ui| {
                for it in new {
                    offer(ui, shared, it, &mut self.open);
                }
            });
        }
        widgets::card(ui, |ui| {
            widgets::row(ui, "Add your own", |ui| {
                if ui.button("Open the folder").clicked() {
                    shared.actions.extend(folder());
                }
            });
            widgets::row(ui, "Add from Git", |ui| {
                let address = self.address.trim();
                let add = Button::new("Add");
                if ui.add_enabled(!address.is_empty(), add).clicked() {
                    shared.actions.push(clone(address));
                    self.address.clear();
                }
                field(ui, &mut self.address, "https://", false);
            });
        });
    }
}

/// Where dictionaries go. It isn't there before the first one.
fn folder() -> Option<Action> {
    let linux = Linux::new()?;
    let folder = linux.home.join(FOLDER);
    let made = linux.create_folders(&linux.content(&folder));
    made.ok().map(|_| Action::Open(OurApp::Files(Some(folder))))
}

/// In sight, since it may ask for a password.
fn clone(address: &str) -> Action {
    let address = quote(address);
    Action::Open(OurApp::Terminal(Some(format!(
        "mkdir -p ~/{FOLDER} && cd ~/{FOLDER} && \
         {{ command -v git >/dev/null || sudo pacman -Syu --needed git; }} && \
         git clone -- {address}"
    ))))
}

fn field(ui: &mut Ui, text: &mut String, hint: &str, secret: bool) -> bool {
    let field = TextEdit::singleline(text)
        .hint_text(hint)
        .password(secret)
        .background_color(theme::palette(ui.visuals()).paper)
        .margin(Margin::symmetric(8, 6))
        .desired_width(200.0);
    ui.add(field).changed()
}

/// Returns whether there is more to see about it.
fn arrow(ui: &mut Ui, id: &str, open: &mut String) -> bool {
    let is_open = open == id;
    let (symbol, hint) = match is_open {
        true => ("up", "Less"),
        false => ("down", "More"),
    };
    if icon_button(ui, symbol, hint).clicked() {
        *open = if is_open { String::new() } else { id.into() };
    }
    is_open
}

fn extension(
    ui: &mut Ui,
    shared: &mut Shared,
    it: &Extension,
    offer: Option<&Offer>,
    open: &mut String,
) {
    let all = &mut shared.settings.extensions;
    let mut changes = all.get(&it.id).cloned().unwrap_or_default();
    let is_open = widgets::row(ui, &it.name, |ui| {
        let is_open = arrow(ui, &it.id, open);
        let mut on = !changes.off;
        widgets::switch(ui, &mut on);
        changes.off = !on;
        match &it.problem {
            Some(problem) => value(ui, problem),
            None if it.is_ours => {}
            None if it.is_program() => value(ui, "Runs a program"),
            None => value(ui, DATA),
        }
        is_open
    });
    if is_open {
        let origin = match (it.is_ours, &it.installed) {
            (true, _) => "",
            (_, Some(version)) => version,
            _ => "Not from the store",
        };
        // Its update may be the first version with a program.
        let runs = it.is_program() || offer.is_some_and(Offer::is_program);
        let trust = if runs { PROGRAM } else { "" };
        let by = by(&it.author, &it.license);
        about(ui, [it.about.clone(), by, origin.into(), trust.into()]);
        widgets::row(ui, "Keyword", |ui| {
            let mut keyword = it.keyword.clone();
            if field(ui, &mut keyword, "", false) {
                keyword.retain(|it| !it.is_whitespace());
                changes.keyword = Some(keyword);
            }
        });
        for option in &it.options {
            widgets::row(ui, &option.title, |ui| {
                let answer = changes.options.entry(option.name.clone()).or_default();
                field(ui, answer, "", option.secret);
            });
        }
        if !it.is_ours {
            buttons(ui, |ui| {
                if it.installed.is_none() {
                    if ui.button("Show in Files").clicked() {
                        let path = Some(it.path.clone());
                        shared.actions.push(Action::Open(OurApp::Files(path)));
                    }
                    return;
                }
                if ui.button("Remove").clicked() {
                    store::remove(&it.id, ui.ctx());
                }
                let new = offer.filter(|new| Some(&new.version) != it.installed.as_ref());
                if let Some(new) = new {
                    get(ui, new, "Update");
                }
            });
        }
    }
    changes.options.retain(|_, it| !it.is_empty());
    if changes != all.get(&it.id).cloned().unwrap_or_default() {
        all.insert(it.id.clone(), changes);
    }
}

fn offer(ui: &mut Ui, shared: &mut Shared, it: &Offer, open: &mut String) {
    let is_open = widgets::row(ui, &it.name, |ui| {
        let is_open = arrow(ui, &it.id, open);
        if !it.is_program() {
            get(ui, it, "Get");
        }
        value(ui, &size(it.size));
        is_open
    });
    if !is_open {
        return;
    }
    about(ui, it.facts());
    buttons(ui, |ui| {
        if it.is_program() {
            get(ui, it, "Install");
        }
        if !it.source.is_empty() && ui.button("Open its page").clicked() {
            shared.actions.push(phone::open(&it.source));
        }
    });
}

/// The lines that say something.
fn about(ui: &mut Ui, lines: [String; 4]) {
    let muted = theme::palette(ui.visuals()).muted;
    for line in lines.into_iter().filter(|it| !it.is_empty()) {
        ui.add(Label::new(RichText::new(line).color(muted)).wrap());
    }
    ui.add_space(8.0);
}

fn buttons(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(add);
    ui.add_space(8.0);
}

/// What it does, or how far that is.
fn get(ui: &mut Ui, offer: &Offer, text: &str) {
    let state = offer.state();
    let gets = state == Some(store::GETTING);
    let button = ui.add_enabled(!gets, Button::new(text));
    if button.clicked() {
        store::install(offer, ui.ctx());
    }
    if let Some(state) = state {
        value(ui, state);
    }
}
