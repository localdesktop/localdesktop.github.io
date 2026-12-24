//! What the desktop knows itself: apps, windows, settings, commands, sums, and what was copied.

use std::cmp::Reverse;

use super::{
    calculator::calculate,
    extension::{Extension, Extensions},
    rank,
    store::{self, Offer},
    uses::{Known, Uses},
    Block, Choice, Found, Icon, Verb, What, FEWER_ROWS, LETTERS, ROWS,
};
use crate::android::{
    bridges::{Bridge, State, DOORS},
    desktop::{
        android_apps,
        apps::{
            files::{
                words::{size, Date},
                File, Tools,
            },
            settings::{Page, PAGES, ROWS as SETTINGS},
            OurApp,
        },
        server::{Selection, Server},
        session::quote,
        shell::{launcher::pin, screenshot::Subject, Action, Shared, Shell},
        system,
    },
    external_display,
    proot::setup::installed,
    wireless_display,
};

/// The ids of blocks. No extension can be called like this.
pub const DESKTOP: &str = "/desktop";
pub const FILES: &str = "/files";
pub const STORE: &str = "/store";
const SUM: &str = "/sum";
const CLIPBOARD: &str = "/clipboard";

/// How many characters of what was copied are shown.
const START: usize = 200;

/// Its name, symbol, more words to find it by, and what it does.
type Command = (&'static str, &'static str, &'static str, Action);

const COMMANDS: [Command; 10] = [
    (
        "All windows",
        "grid",
        "overview desktops",
        Action::Do(Shell::overview),
    ),
    (
        "Clipboard",
        "paste",
        "history copied",
        Action::Do(|shell, server| shell.toggle_clipboard(server, true)),
    ),
    (
        "Screenshot",
        "picture",
        "print screen capture",
        Action::Screenshot(Subject::Screen),
    ),
    (
        "Screenshot of a part",
        "picture",
        "print area window capture",
        Action::Screenshot(Subject::Choice),
    ),
    (
        "Force quit",
        "close",
        "kill task manager memory processes hangs",
        Action::Do(|shell, server| shell.open_list(server)),
    ),
    (
        "Dark mode",
        "moon",
        "theme light night",
        Action::Do(|shell, _| shell.shared.settings.toggle_dark()),
    ),
    (
        "Mute",
        "muted",
        "sound volume silent unmute",
        Action::Do(|_, _| system::mute()),
    ),
    (
        "On-screen keyboard",
        "keyboard",
        "type touch",
        Action::Do(|shell, _| external_display::show_keyboard(&shell.shared.android_app)),
    ),
    (
        "Next keyboard layout",
        "keyboard",
        "language switch",
        Action::Do(|shell, _| shell.shared.settings.next_layout()),
    ),
    (
        "Wireless display",
        "display",
        "cast monitor",
        Action::Do(|shell, _| wireless_display::open(&shell.shared.android_app)),
    ),
];

/// Those that end everything.
const ENDS: [Command; 2] = [
    ("Restart desktop", "restore", "reboot", Action::Restart),
    (
        "Quit Local Desktop",
        "close",
        "exit shut down",
        Action::Quit,
    ),
];

/// All that fit, each block with the best first. `query` is in lower case.
pub fn blocks(
    query: &str,
    server: &Server,
    shared: &Shared,
    extensions: &Extensions,
    uses: &Uses,
) -> Vec<Block> {
    let sum = calculate(query).map(|result| Found {
        about: format!("{query} ="),
        icon: Icon::Symbol("plus"),
        actions: Choice::paste(What::Text(result.clone())).into(),
        title: result,
        ..Found::default()
    });
    let sum = Block {
        id: SUM.into(),
        title: "Calculator".into(),
        found: sum.into_iter().collect(),
        most: 1,
        ..Block::default()
    };

    let copied = shared.history.find(query).map(|it| {
        let content = Some(Selection::Ours(it.content.clone()));
        let copy = Action::Copy(content.clone());
        let (title, symbol) = match &*it.content {
            it if it.picture.is_some() => ("Picture", "picture"),
            it if !it.files.is_empty() => ("", "file"),
            _ => ("", "text"),
        };
        Found {
            title: match title {
                "" => it.words.chars().take(START).collect(),
                title => title.into(),
            },
            icon: Icon::Symbol(symbol),
            actions: vec![
                Choice::act("Paste", Action::Paste(content)),
                Choice::act("Copy", copy),
            ],
            ..Found::default()
        }
    });
    let copied = Block {
        id: CLIPBOARD.into(),
        title: "Clipboard".into(),
        found: copied.collect(),
        most: FEWER_ROWS,
        best: LETTERS,
        ..Block::default()
    };
    let desktop = desktop(query, server, shared, extensions, &uses.of(DESKTOP));
    vec![sum, desktop, copied]
}

fn desktop(
    query: &str,
    server: &Server,
    shared: &Shared,
    extensions: &Extensions,
    known: &Known,
) -> Block {
    let mut all = Vec::new();
    let mut add = |words: &str, found: Found| {
        if let Some(rank) = rank(&found.title, words, query) {
            all.push((known.place(&found.id, query, rank), found));
        }
    };
    let entries = &shared.entries;
    for entry in entries.all().iter().chain(&entries.android) {
        let more = entry.actions.iter();
        let more =
            more.map(|(name, it)| Choice::new(name, Verb::Start(entry.clone(), Some(it.clone()))));
        let mut actions = vec![Choice::new("Open", Verb::Start(entry.clone(), None))];
        actions.extend(more);
        let (name, action) = pin(entry, &shared.settings);
        actions.push(Choice::act(name, action));
        let is_android = entry.id.starts_with(android_apps::PREFIX);
        let found = Found {
            id: entry.id.clone(),
            title: entry.name.clone(),
            note: if is_android { "Android" } else { "App" }.into(),
            icon: Icon::Picture(entry.icon.clone()),
            actions,
            ..Found::default()
        };
        add(&entry.keywords.join(" "), found);
    }
    for window in server.main_windows() {
        let (app, icon) = match entries.of_window(&window.app_id) {
            Some(entry) => (&entry.name, &entry.icon),
            None => (&window.app_id, &window.app_id),
        };
        let found = Found {
            title: window.title(),
            about: app.clone(),
            note: "Window".into(),
            icon: Icon::Picture(icon.clone()),
            actions: vec![
                Choice::act("Show", Action::Raise(window.id)),
                Choice::act("Close", Action::Close(window.id)),
            ],
            ..Found::default()
        };
        add(app, found);
    }

    for it in extensions.used().filter(|it| !it.keyword.is_empty()) {
        let found = Found {
            id: format!("ask {}", it.id),
            title: it.name.clone(),
            about: it.about.clone(),
            note: it.keyword.clone(),
            icon: it.icon.clone(),
            actions: vec![Choice::new("Search", Verb::Enter(it.id.clone()))],
            ..Found::default()
        };
        add(&it.keyword, found);
    }
    for (name, symbol, words, command) in ENDS {
        let found = Found {
            title: name.into(),
            note: "Command".into(),
            icon: Icon::Symbol(symbol),
            detail: "All apps close, also those with changes that aren't saved.".into(),
            actions: vec![Choice::act(name, command)],
            asks: true,
            ..Found::default()
        };
        add(words, found);
    }

    // The rest has a symbol and one thing to do.
    let mut add_row = |(name, symbol, words): (&str, _, &str), about: &str, note: &str, action| {
        let found = Found {
            id: format!("{symbol} {name}"),
            title: name.into(),
            about: about.into(),
            note: note.into(),
            icon: Icon::Symbol(symbol),
            actions: vec![Choice::act("Open", action)],
            ..Found::default()
        };
        add(words, found);
    };
    for (name, symbol, words, command) in COMMANDS {
        add_row((name, symbol, words), "", "Command", command);
    }
    let several = shared.screens.len() > 1;
    for (page, symbol) in PAGES {
        if several || page != Page::Displays {
            let action = Action::ShowSettings(page);
            add_row((page.title(), symbol, "settings"), "", "Settings", action);
        }
    }
    let has_english = shared.settings.english_apps || !entries.language.words.starts_with("en_");
    for (page, name, words) in SETTINGS {
        let page = match *name {
            "Size" if several => Page::Displays,
            "Linux apps in English" if !has_english => continue,
            _ => *page,
        };
        let action = Action::ShowSettings(page);
        add_row((name, "settings", words), page.title(), "Settings", action);
    }
    for bridge in Bridge::ALL {
        let about = bridge.about();
        let note = match bridge.state() {
            State::Unavailable => continue,
            State::On => "Connected",
            _ => "Connect",
        };
        let row = (about.name, about.symbol, about.words);
        add_row(row, about.text, note, Action::Connect(bridge, None));
    }
    for door in DOORS {
        let row = (door.name, door.symbol, door.words);
        add_row(row, "", "Android settings", Action::Door(door));
    }

    all.sort_by_key(|it| it.0);
    Block {
        id: DESKTOP.into(),
        title: "Apps and windows".into(),
        best: all.first().map_or(LETTERS, |it| it.0 .0),
        found: all.into_iter().map(|it| it.1).collect(),
        most: ROWS,
        ..Block::default()
    }
}

/// Where a file goes: how well it fits, how deep it lies, and the newest first.
pub fn file_place(file: &File, query: &str, known: &Known) -> impl Ord {
    let path = file.path.to_string_lossy();
    let name = file.path.file_name().unwrap_or_default().to_string_lossy();
    let rank = rank(&name, "", query).unwrap_or(LETTERS);
    let depth = file.path.components().count();
    (
        known.place(&path, query, rank),
        depth,
        Reverse(file.modified),
    )
}

pub fn file(file: &File, tools: &Tools) -> Found {
    let path = &file.path;
    let text = path.to_string_lossy().into_owned();
    let folder = path.parent().unwrap_or(path);
    let folder = folder.strip_prefix(&tools.linux.home).unwrap_or(folder);
    let copied = Some(Selection::from(std::slice::from_ref(path)));
    let mut actions = vec![
        Choice::new("Open", Verb::Open(text.clone())),
        Choice::new("Show in Files", Verb::Show(path.clone())),
        Choice::act("Copy", Action::Copy(copied)),
        Choice::new("Copy the path", Verb::Copy(What::Text(text.clone()))),
    ];
    if file.is_folder {
        // Our own app opens those.
        actions.remove(0);
    }
    Found {
        id: text,
        title: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into(),
        about: folder.to_string_lossy().into(),
        note: Date::new(file.modified).in_words(),
        icon: Icon::File(file.is_folder, file.symbol),
        actions,
        ..Found::default()
    }
}

pub fn files(found: Vec<Found>) -> Block {
    Block {
        id: FILES.into(),
        title: "Files".into(),
        found,
        most: ROWS,
        ..Block::default()
    }
}

/// What has to be installed before this can answer, if there is something.
pub fn needs(extension: &Extension) -> Option<Block> {
    let mut needs = extension.needs.clone();
    if !needs.is_empty() {
        let installed = installed();
        needs.retain(|it| !installed.contains(it));
    }
    let names: Vec<_> = needs.iter().map(quote).collect();
    let install = format!("sudo pacman -Syu --needed {}", names.join(" "));
    let install = Action::Open(OurApp::Terminal(Some(install)));
    let found = Found {
        title: "Install what it needs".into(),
        about: needs.join(", "),
        icon: Icon::Symbol("download"),
        actions: vec![Choice::act("Install", install)],
        ..Found::default()
    };
    (!needs.is_empty()).then(|| Block {
        id: extension.id.clone(),
        title: extension.name.clone(),
        found: vec![found],
        most: 1,
        best: LETTERS,
        ..Block::default()
    })
}

/// What isn't there yet, and could answer.
pub fn offers(query: &str, extensions: &Extensions) -> Block {
    let keyword = query.split_whitespace().next().unwrap_or_default();
    let fits = |it: &&Offer| {
        let rank = rank(&it.name, &it.words, keyword);
        extensions.get(&it.id).is_none() && rank.is_some_and(|it| it < LETTERS)
    };
    let offers = store::offers();
    let offers = offers.iter().filter(fits).filter(|_| keyword.len() > 2);
    Block {
        id: STORE.into(),
        title: "More".into(),
        found: offers.take(FEWER_ROWS).map(offer).collect(),
        most: ROWS,
        ..Block::default()
    }
}

/// If Linux doesn't see Android's yet.
pub fn more_files() -> Option<Found> {
    let connect = Action::Connect(Bridge::Files, None);
    (Bridge::Files.state() == State::Off).then(|| Found {
        title: "Search Android's files too".into(),
        icon: Icon::Symbol(Bridge::Files.about().symbol),
        actions: vec![Choice::act("Connect", connect)],
        note: "Connect".into(),
        ..Found::default()
    })
}

fn offer(offer: &Offer) -> Found {
    let verb = if offer.is_program() { "Install" } else { "Get" };
    let mut actions = vec![Choice::new(verb, Verb::Get(offer.clone().into()))];
    if !offer.source.is_empty() {
        actions.push(Choice::new(
            "Open its page",
            Verb::Open(offer.source.clone()),
        ));
    }
    Found {
        title: format!("Get {}", offer.name),
        about: offer.about.clone(),
        note: offer.state().map_or_else(|| size(offer.size), Into::into),
        icon: Icon::Symbol("download"),
        detail: offer.facts().join("\n\n"),
        actions,
        asks: offer.is_program(),
        ..Found::default()
    }
}
