//! Finds things for the launcher: what is on the desktop, files, and what extensions know.

mod calculator;
pub mod extension;
mod own;
mod program;
pub mod store;
mod table;
mod uses;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        mpsc::{channel, Receiver, RecvTimeoutError, TryRecvError},
        Arc, Mutex, OnceLock, Weak,
    },
    thread,
    time::{Duration, Instant},
};

use egui::Context;
use serde::{Deserialize, Deserializer};

use self::{
    extension::Extensions,
    program::{Program, Request},
    store::Offer,
    uses::Uses,
};
use super::{
    apps::{
        files::{self, Tools},
        OurApp,
    },
    entries::Entry,
    pictures::host_path,
    server::{Content, CopiedPicture, Server},
    session::quote,
    shell::{phone::open, Action, Shared},
};

/// Dictionaries this fast are there together with the apps. Nobody feels this wait.
const PATIENCE: Duration = Duration::from_millis(12);
/// The best files are first among those that were found by then.
const COLLECT: Duration = Duration::from_millis(150);
/// Programs aren't asked for every letter.
const CALM: Duration = Duration::from_millis(80);
/// What a source answers at most.
const MOST: usize = 200;
/// The rows of a source next to others, and those of one that was added.
const ROWS: usize = 5;
const FEWER_ROWS: usize = 3;
/// How many programs may run.
const PROGRAMS: usize = 3;
/// How long they stay when search isn't used, in case it is again.
const REST: Duration = Duration::from_secs(30);

/// How well something fits what was typed, best first, and `LETTERS` if only the letters are in
/// this order. `query` is in lower case.
pub fn rank(name: &str, words: &str, query: &str) -> Option<usize> {
    let name = name.to_lowercase();
    let at_word = |(at, _): (usize, &str)| !name[..at].ends_with(char::is_alphanumeric);
    match name.find(query) {
        Some(0) if name.len() == query.len() => return Some(0),
        Some(0) => return Some(1),
        Some(_) if name.match_indices(query).any(at_word) => return Some(2),
        Some(_) => return Some(3),
        None => {}
    }
    let words = words.to_lowercase();
    let mut parts = query.split_whitespace();
    if parts.all(|it| words.contains(it) || name.contains(it)) {
        return Some(4);
    }
    // `lo wr` is LibreOffice Writer, and `ffx` is Firefox.
    let mut rest = name.chars();
    let mut letters = query.chars().filter(|it| !it.is_whitespace());
    let in_order = name.chars().next() == query.chars().next();
    (in_order && letters.all(|it| rest.any(|other| other == it))).then_some(LETTERS)
}

const LETTERS: usize = 5;

/// Something that was found, whoever found it. Programs write it as JSON.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Found {
    /// The same every time, to know what is used.
    pub id: String,
    pub title: String,
    pub about: String,
    /// At the right.
    pub note: String,
    pub icon: Icon,
    /// More words to find it by.
    words: String,
    /// Markdown.
    pub detail: String,
    /// The first one is for Enter.
    pub actions: Vec<Choice>,
    /// Enter only shows what it is.
    #[serde(skip)]
    pub asks: bool,
}

#[derive(Clone)]
pub enum Icon {
    /// One of `icons::SYMBOLS`.
    Symbol(&'static str),
    /// Of a file, or a folder: see `file_icons::picture`.
    File(bool, &'static str),
    /// A picture's path, or its name in the icon theme.
    Picture(String),
    /// A character.
    Text(String),
}

impl Default for Icon {
    fn default() -> Self {
        Self::Symbol("search")
    }
}

impl<'de> Deserialize<'de> for Icon {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        String::deserialize(from).map(Into::into)
    }
}

impl From<String> for Icon {
    fn from(text: String) -> Self {
        // Some emoji are made of ten characters.
        let is_text = !text.is_ascii() && !text.contains([' ', '.', '/']);
        match text.chars().count() {
            0 => Self::default(),
            1 => Self::Text(text),
            ..=10 if is_text => Self::Text(text),
            _ => Self::Picture(text),
        }
    }
}

impl Icon {
    /// Names of files are meant in this folder.
    fn within(self, folder: &Path) -> Self {
        match self {
            Self::Picture(name) if name.contains(['.', '/']) => {
                let path = folder.join(&name).to_string_lossy().into_owned();
                let is_file = host_path(&path).is_file();
                Self::Picture(if is_file { path } else { name })
            }
            icon => icon,
        }
    }
}

/// What can be done with something.
#[derive(Clone, Deserialize)]
pub struct Choice {
    pub name: String,
    #[serde(flatten)]
    verb: Verb,
    /// For `run`.
    #[serde(default)]
    terminal: bool,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Verb {
    Paste(What),
    Copy(What),
    Open(String),
    Show(PathBuf),
    Run(String),
    /// Search in there, with the same program.
    Page(String),
    /// Tell the program.
    Call(String),
    #[serde(skip)]
    Do(Action),
    /// An app, or one of the other things it can start with.
    #[serde(skip)]
    Start(Arc<Entry>, Option<String>),
    /// Ask only this extension.
    #[serde(skip)]
    Enter(String),
    /// Something from the store.
    #[serde(skip)]
    Get(Box<Offer>),
}

#[derive(Clone, Deserialize)]
#[serde(untagged)]
enum What {
    Text(String),
    File { file: PathBuf },
}

impl Choice {
    fn new(name: impl Into<String>, verb: Verb) -> Self {
        Self {
            name: name.into(),
            verb,
            terminal: false,
        }
    }

    fn act(name: impl Into<String>, action: Action) -> Self {
        Self::new(name, Verb::Do(action))
    }

    fn paste(what: What) -> [Self; 2] {
        let copy = Self::new("Copy", Verb::Copy(what.clone()));
        [Self::new("Paste", Verb::Paste(what)), copy]
    }
}

impl What {
    fn content(&self) -> Content {
        let file = match self {
            Self::Text(text) => return text.clone().into(),
            Self::File { file } => file,
        };
        let data = fs::read(host_path(&file.to_string_lossy()));
        match (table::picture_type(file), data) {
            (Some(mime_type), Ok(data)) => Content {
                picture: Some(CopiedPicture {
                    mime_type: mime_type.into(),
                    data: data.into(),
                }),
                ..Content::default()
            },
            _ => std::slice::from_ref(file).into(),
        }
    }
}

/// What one source found.
#[derive(Default)]
pub struct Block {
    /// One of ours, or the id of an extension.
    pub id: String,
    pub title: String,
    pub found: Vec<Found>,
    /// How many of them are shown next to other blocks.
    pub most: usize,
    /// Instead of them, such as "No network".
    pub message: String,
    /// See `rank`.
    best: usize,
}

/// What the blocks are about. Threads that still look for it stop when it is gone.
struct Asked {
    text: String,
    only: Option<String>,
    page: Option<String>,
    since: Instant,
    _alive: Arc<()>,
    /// Until all of them answered.
    tables: Option<Receiver<Block>>,
    wants_files: bool,
    files: Option<files::Search>,
    /// The programs to ask once nobody types.
    programs: Vec<String>,
    /// What the store has is still to come.
    wants_offers: bool,
}

pub struct Search {
    extensions: Extensions,
    uses: Uses,
    programs: Vec<Program>,
    tools: Arc<OnceLock<Option<Tools>>>,
    /// The id and the title of the only source to ask.
    pub only: Option<(String, String)>,
    /// Where the user went in there: titles, and what the program calls it.
    pub pages: Vec<(String, String)>,
    /// They only grow at the end, so that what was chosen stays where it is.
    pub blocks: Vec<Block>,
    asked: Option<Asked>,
}

impl Search {
    pub fn new() -> Self {
        Self {
            extensions: Extensions::default(),
            uses: Uses::load(),
            programs: Vec::new(),
            tools: Arc::default(),
            only: None,
            pages: Vec::new(),
            blocks: Vec::new(),
            asked: None,
        }
    }

    /// Search opens.
    pub fn open(&mut self, ctx: &Context, shared: &Shared) {
        self.extensions.reload(&shared.settings);
        store::refresh(ctx);
        let (tools, ctx) = (self.tools.clone(), ctx.clone());
        thread::spawn(move || {
            tools.get_or_init(|| Tools::new(&ctx));
            ctx.request_repaint();
        });
    }

    /// Nothing is asked anymore.
    pub fn close(&mut self) {
        self.asked = None;
        self.only = None;
        self.pages.clear();
        self.blocks.clear();
    }

    /// In every pass while it is closed.
    pub fn rest(&mut self, ctx: &Context) {
        if self.asked.is_some() {
            self.close();
        }
        self.programs.retain(|it| it.used.elapsed() < REST);
        if let Some(last) = self.programs.iter().map(|it| it.used).min() {
            ctx.request_repaint_after(REST.saturating_sub(last.elapsed()));
        }
    }

    /// Ask only the source with this keyword, if there is one.
    pub fn enter(&mut self, keyword: &str) -> bool {
        let mut all = self.extensions.used();
        let found = all.find(|it| !keyword.is_empty() && it.keyword.eq_ignore_ascii_case(keyword));
        let found = found.map(|it| (it.id.clone(), it.name.clone()));
        let is_new = found.is_some() && self.only.is_none();
        if is_new {
            self.only = found;
        }
        is_new
    }

    /// Back to the page before, or to all sources.
    pub fn leave(&mut self) {
        if self.pages.pop().is_none() {
            self.only = None;
        }
    }

    /// More may be found.
    pub fn is_busy(&self) -> bool {
        self.programs.iter().any(|it| it.busy.is_some())
            || self.asked.as_ref().is_some_and(|it| {
                let files = it.files.as_ref().is_some_and(|it| !it.done);
                it.tables.is_some() || it.wants_files || files || !it.programs.is_empty()
            })
    }

    /// Look for this, and take in what was found since the last pass. Returns whether the blocks
    /// are other ones now.
    pub fn update(&mut self, ctx: &Context, text: &str, server: &Server, shared: &Shared) -> bool {
        let text = text.trim();
        let only = self.only.as_ref().map(|it| &it.0);
        let page = self.pages.last().map(|it| &it.1);
        let same = self.asked.as_ref().is_some_and(|it| {
            it.text == text && it.only.as_ref() == only && it.page.as_ref() == page
        });
        let is_new = self.extensions.refresh(&shared.settings) || !same;
        if is_new {
            self.start(ctx, text, server, shared);
        }
        self.receive(ctx);
        is_new
    }

    fn start(&mut self, ctx: &Context, text: &str, server: &Server, shared: &Shared) {
        self.asked = None;
        let query = text.to_lowercase();
        let only = self.only.as_ref().map(|it| it.0.clone());
        // One letter says nothing, unless it is a word, as in Chinese.
        let is_word = text.chars().nth(1).is_some() || !text.is_ascii();
        self.blocks = own::blocks(&query, server, shared, &self.extensions, &self.uses);
        self.blocks.retain(|it| match &only {
            Some(only) => it.id == *only,
            None => is_word || it.id == own::DESKTOP,
        });

        let asked = |it: &&extension::Extension| match &only {
            Some(only) => it.id == *only,
            None => it.everywhere && is_word,
        };
        let asked: Vec<_> = self.extensions.used().filter(asked).cloned().collect();
        self.programs.iter_mut().for_each(Program::forget);
        let programs = asked.iter().filter(|it| it.is_program()).take(PROGRAMS);
        let programs = programs.map(|it| it.id.clone()).collect();
        let (alive, (sender, tables)) = (Arc::new(()), channel());
        let most = if only.is_some() { MOST } else { MOST / 10 };
        let (waits, uses) = (Arc::downgrade(&alive), self.uses.clone());
        let (ctx, words) = (ctx.clone(), query.clone());
        thread::spawn(move || {
            // One at a time, since a table can be large, and letters come fast.
            static SCAN: Mutex<()> = Mutex::new(());
            let _scan = SCAN.lock();
            for extension in &asked {
                if is_over(&waits) {
                    return;
                }
                if let Some(block) = table::search(extension, &words, &uses, most, &waits) {
                    let _ = sender.send(block);
                }
                ctx.request_repaint();
            }
            drop(sender);
            ctx.request_repaint();
        });
        let until = Instant::now() + PATIENCE;
        let is_done = loop {
            match tables.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(block) => self.blocks.push(block),
                Err(error) => break error == RecvTimeoutError::Disconnected,
            }
        };
        self.blocks.retain(|it| !it.found.is_empty());
        // An app that hardly fits isn't before a word that does.
        self.blocks.sort_by_key(|it| it.best == LETTERS);
        self.asked = Some(Asked {
            wants_files: only.as_ref().map_or(is_word, |it| it == own::FILES),
            wants_offers: only.as_ref().is_none_or(|it| it == own::STORE) && query.len() > 2,
            text: text.into(),
            only,
            page: self.pages.last().map(|it| it.1.clone()),
            since: Instant::now(),
            _alive: alive,
            tables: (!is_done).then_some(tables),
            files: None,
            programs,
        });
    }

    fn receive(&mut self, ctx: &Context) {
        let Some(asked) = &mut self.asked else {
            return;
        };
        let query = asked.text.to_lowercase();
        if let Some(tables) = &asked.tables {
            loop {
                match tables.try_recv() {
                    Ok(block) => push(&mut self.blocks, block),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        asked.tables = None;
                        break;
                    }
                }
            }
        }

        if let (true, Some(tools)) = (asked.wants_files, self.tools.get()) {
            asked.wants_files = false;
            asked.files = tools.as_ref().filter(|_| !query.is_empty()).map(|tools| {
                files::Search::start(&tools.linux.home, query.clone(), false, true, tools)
            });
        }
        if let (Some(files), Some(Some(tools))) = (&mut asked.files, self.tools.get()) {
            files.update();
            let left = COLLECT.saturating_sub(asked.since.elapsed());
            if files.done || left.is_zero() {
                let known = self.uses.of(own::FILES);
                let mut new = std::mem::take(&mut files.found);
                new.sort_by_cached_key(|it| own::file_place(it, &query, &known));
                let new = new.iter().map(|it| own::file(it, tools)).collect();
                push(&mut self.blocks, own::files(new));
            } else {
                ctx.request_repaint_after(left);
            }
        }

        let calm = CALM.saturating_sub(asked.since.elapsed());
        if calm.is_zero() || asked.text.is_empty() {
            let request = Request::Search {
                search: asked.text.clone(),
                page: asked.page.clone(),
            };
            for id in std::mem::take(&mut asked.programs) {
                self.ask(ctx, &id, &request);
            }
        } else if !asked.programs.is_empty() {
            ctx.request_repaint_after(calm);
        }
        self.listen(ctx, &query);

        let is_busy = self.is_busy();
        let asked = self.asked.as_mut().filter(|_| !is_busy);
        if asked.is_some_and(|it| std::mem::take(&mut it.wants_offers)) {
            let mut offers = own::offers(&query, &self.extensions);
            if self.blocks.is_empty() {
                offers.found.extend(own::more_files());
            }
            push(&mut self.blocks, offers);
        }
        // How far they are.
        if let Some(block) = self.blocks.iter_mut().find(|it| it.id == own::STORE) {
            for new in own::offers(&query, &self.extensions).found {
                let mut old = block.found.iter_mut();
                if let Some(old) = old.find(|it| it.title == new.title) {
                    old.note = new.note;
                }
            }
        }
    }

    /// Start the program if it doesn't run.
    fn ask(&mut self, ctx: &Context, id: &str, request: &Request) {
        let Some(extension) = self.extensions.get(id) else {
            return;
        };
        let same = |it: &Program| it.id != id || it.is_ready_for(extension);
        self.programs.retain(same);
        let mut running = self.programs.iter_mut();
        if let Some(program) = running.find(|it| it.id == id) {
            return program.ask(request);
        }
        if let Some(needs) = own::needs(extension) {
            return push(&mut self.blocks, needs);
        }
        if self.programs.len() >= PROGRAMS {
            self.programs.sort_by_key(|it| it.used);
            self.programs.remove(0);
        }
        match Program::start(ctx, extension) {
            Ok(mut program) => {
                program.ask(request);
                self.programs.push(program);
            }
            Err(error) => log::warn!("Failed to start the search extension {id}: {error}"),
        }
    }

    /// To what the programs say.
    fn listen(&mut self, ctx: &Context, query: &str) {
        let Some(asked) = &self.asked else { return };
        for program in &mut self.programs {
            let answers = program.answers(ctx);
            let is_asked = |it: &extension::Extension| match &asked.only {
                Some(only) => it.id == *only,
                None => it.everywhere,
            };
            let extension = self.extensions.get(&program.id);
            let Some(extension) = extension.filter(|it| is_asked(it)) else {
                continue;
            };
            for mut answer in answers {
                if !answer.sorted {
                    let known = self.uses.of(&program.id);
                    let place = |it: &Found| {
                        let rank = rank(&it.title, &it.words, query).unwrap_or(LETTERS);
                        known.place(&it.id, query, rank)
                    };
                    answer.items.sort_by_cached_key(place);
                }
                let block = Block {
                    id: program.id.clone(),
                    title: extension.name.clone(),
                    found: answer.items,
                    most: FEWER_ROWS,
                    message: answer.error.or(answer.say).unwrap_or_default(),
                    best: LETTERS,
                };
                push(&mut self.blocks, block);
            }
        }
        self.programs.retain(|it| !it.has_ended);
    }

    /// Do this with something in this block. Returns whether something else can be typed now.
    pub fn choose(
        &mut self,
        ctx: &Context,
        shared: &mut Shared,
        (source, found): (&str, &Found),
        choice: &Choice,
    ) -> bool {
        if let Some(asked) = self.asked.as_ref().filter(|_| !found.id.is_empty()) {
            self.uses.add(source, &found.id, &asked.text.to_lowercase());
        }
        let action = match &choice.verb {
            Verb::Do(action) => action.clone(),
            Verb::Paste(what) => Action::Paste(Some(what.content().into())),
            Verb::Copy(what) => Action::Copy(Some(what.content().into())),
            Verb::Open(what) => open(what),
            Verb::Show(path) => Action::Open(OurApp::Files(Some(path.clone()))),
            Verb::Run(command) if choice.terminal => {
                Action::Open(OurApp::Terminal(Some(command.clone())))
            }
            // One with a mistake doesn't end the shell of the session.
            Verb::Run(command) => Action::Run(format!("sh -c {}", quote(command))),
            Verb::Start(entry, None) => entry.start(None),
            Verb::Start(entry, Some(command)) => entry.run(command, None),
            Verb::Enter(id) => {
                self.only = Some((id.clone(), found.title.clone()));
                return true;
            }
            Verb::Page(page) => {
                if let Some(extension) = self.extensions.get(source) {
                    self.only = Some((source.into(), extension.name.clone()));
                    self.pages.push((found.title.clone(), page.clone()));
                }
                return true;
            }
            Verb::Call(what) => {
                self.ask(ctx, source, &Request::Call { call: what.clone() });
                // What it finds may be different now.
                self.asked = None;
                return false;
            }
            Verb::Get(offer) => {
                store::install(offer, ctx);
                return false;
            }
        };
        shared.actions.push(action);
        false
    }
}

/// What comes late goes below, and what is above it doesn't grow anymore.
fn push(blocks: &mut Vec<Block>, mut block: Block) {
    if let Some(same) = blocks.iter_mut().find(|it| it.id == block.id) {
        same.found.append(&mut block.found);
        same.found.truncate(MOST);
        if !block.message.is_empty() {
            same.message = block.message;
        }
    } else if !block.found.is_empty() || !block.message.is_empty() {
        if let Some(last) = blocks.last_mut() {
            last.most = last.most.min(last.found.len());
        }
        block.found.truncate(MOST);
        blocks.push(block);
    }
}

/// Nobody waits for it anymore.
fn is_over(asked: &Weak<()>) -> bool {
    asked.strong_count() == 0
}
