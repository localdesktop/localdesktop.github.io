//! The menus of Linux apps. There are two ways to tell them: `com.canonical.dbusmenu` (most apps) and
//! `org.gtk.Menus` with `org.gtk.Actions` (LibreOffice). Of both we fetch all there is as soon as
//! anything changed.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
    time::{Duration, Instant},
};

use egui::Context;

use super::wire::{Args, Connection, Message, Value, VARIANTS};
use crate::android::desktop::menus::{Command, Item, Menu};

const CANONICAL: &str = "com.canonical.dbusmenu";
const GTK_MENUS: &str = "org.gtk.Menus";
const GTK_ACTIONS: &str = "org.gtk.Actions";

/// The signals about changes.
pub const INTERFACES: [&str; 3] = [CANONICAL, GTK_MENUS, GTK_ACTIONS];

/// An app that changes its menus all the time is not asked more often.
const PAUSE: Duration = Duration::from_millis(100);

/// GTK's menus may contain themselves.
const DEEPEST: usize = 8;
const MOST_ITEMS: usize = 5000;
const LONGEST_TITLE: usize = 100;

/// Where the app that owns a window tells its menus, and what it told.
#[derive(Clone, Debug)]
pub struct Source(Arc<App>);

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Debug)]
struct App {
    /// Its name on the bus.
    name: String,
    /// Of the menu bar.
    path: String,
    /// It isn't a menu bar, but the only menu there is.
    is_single: bool,
    /// GTK has the actions of the app, the window and the menu bar at these paths, and puts these
    /// words before their names.
    actions: Option<[(&'static str, String); 3]>,
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    menus: Vec<Menu>,
    asked: Option<Instant>,
    /// They changed since we asked.
    stale: bool,
    /// So many answers are on their way.
    awaited: usize,
    gtk: Gtk,
}

/// What a GTK app told so far.
#[derive(Debug, Default)]
struct Gtk {
    groups: HashSet<u32>,
    /// By their groups and numbers.
    menus: HashMap<(i64, i64), Vec<Value>>,
    actions: HashMap<String, Action>,
}

#[derive(Debug)]
struct Action {
    enabled: bool,
    /// The type of what it wants to be called with.
    wants: Option<u8>,
    state: Option<Value>,
}

/// How a Linux app knows one of its menus or commands.
#[derive(Clone, Debug, PartialEq)]
pub enum Remote {
    Canonical(i32),
    Gtk {
        action: String,
        /// With its type.
        target: Option<(u8, Value)>,
    },
}

impl Source {
    pub fn canonical(name: String, path: String) -> Self {
        Self::new(name, path, false, None)
    }

    /// Of an icon in the bar.
    pub fn single(name: String, path: String) -> Self {
        Self::new(name, path, true, None)
    }

    pub fn path(&self) -> &str {
        &self.0.path
    }

    pub fn gtk(name: String, path: String, app: String, window: String) -> Self {
        let actions = [("app", app), ("win", window), ("unity", path.clone())];
        Self::new(name, path, false, Some(actions))
    }

    fn new(
        name: String,
        path: String,
        is_single: bool,
        actions: Option<[(&'static str, String); 3]>,
    ) -> Self {
        Self(Arc::new(App {
            name,
            path,
            is_single,
            actions,
            state: Mutex::default(),
        }))
    }
}

impl App {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What we know is no longer up to date.
    fn expire(&self, ctx: &Context) {
        if !std::mem::replace(&mut self.state().stale, true) {
            ctx.request_repaint();
        }
    }

    fn has(&self, path: &str) -> bool {
        let mut actions = self.actions.iter().flatten();
        self.path == path || actions.any(|(_, it)| it == path)
    }

    /// Where an action is, and its name there.
    fn find<'a>(&self, action: &'a str) -> Option<(&str, &'a str)> {
        let (prefix, name) = action.split_once('.')?;
        let mut actions = self.actions.iter().flatten();
        let (_, path) = actions.find(|(it, _)| *it == prefix)?;
        Some((path, name))
    }
}

pub struct Menus {
    connection: Arc<Connection>,
    ctx: Context,
    /// Those that were asked. They live as long as the windows.
    apps: Mutex<Vec<Weak<App>>>,
}

impl Menus {
    pub fn new(connection: Arc<Connection>, ctx: Context) -> Self {
        Self {
            connection,
            ctx,
            apps: Mutex::default(),
        }
    }

    fn apps(&self) -> MutexGuard<'_, Vec<Weak<App>>> {
        self.apps.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn of(self: &Arc<Self>, Source(app): &Source) -> Vec<Menu> {
        let mut state = app.state();
        let menus = state.menus.clone();
        let new = state.asked.is_none();
        if state.awaited > 0 || !(new || state.stale) || !self.connection.is_open() {
            return menus;
        }
        let rest = PAUSE.saturating_sub(state.asked.map_or(PAUSE, |it| it.elapsed()));
        if !rest.is_zero() {
            self.ctx.request_repaint_after(rest);
            return menus;
        }
        state.asked = Some(Instant::now());
        state.stale = false;
        let gtk = std::mem::take(&mut state.gtk);
        drop(state);

        if new {
            let mut apps = self.apps();
            apps.retain(|it| it.strong_count() > 0);
            apps.push(Arc::downgrade(app));
        }
        if let Some(actions) = &app.actions {
            if !gtk.groups.is_empty() {
                let groups: Vec<_> = gtk.groups.into_iter().collect();
                let end = Args::default().numbers(&groups);
                self.tell(app, [&app.path, GTK_MENUS, "End"], end);
            }
            for (prefix, path) in actions {
                let to = [path.as_str(), GTK_ACTIONS, "DescribeAll"];
                self.ask(app, to, Args::default(), |state, answer| {
                    state.gtk.add_actions(prefix, answer);
                });
            }
            self.ask_groups(app, [0].into());
        } else {
            let properties = [
                "type",
                "label",
                "enabled",
                "visible",
                "shortcut",
                "toggle-state",
                "children-display",
            ];
            let args = Args::default().signed(0).signed(-1).texts(&properties);
            let is_single = app.is_single;
            self.ask(
                app,
                [&app.path, CANONICAL, "GetLayout"],
                args,
                move |state, answer| {
                    // The app told of these changes before it answered.
                    state.stale = false;
                    let layout = answer.get(1).map_or(&[][..], Value::list);
                    let items = layout.get(2).map_or(&[][..], Value::list);
                    let items = items.iter().filter_map(canonical).collect();
                    state.menus = match is_single {
                        true => vec![Menu {
                            title: String::new(),
                            items: tidy(items),
                            remote: Some(Remote::Canonical(0)),
                        }],
                        false => bar(items),
                    };
                },
            );
        }
        menus
    }

    /// Ask for a part of the menus. An error is an empty answer.
    fn ask(
        self: &Arc<Self>,
        app: &Arc<App>,
        [path, interface, member]: [&str; 3],
        args: Args,
        take: impl FnOnce(&mut State, &[Value]) + Send + 'static,
    ) {
        app.state().awaited += 1;
        let (menus, weak) = (self.clone(), Arc::downgrade(app));
        let taker = move |answer: Option<Vec<Value>>| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            take(&mut app.state(), &answer.unwrap_or_default());
            let missing = app.state().gtk.missing_groups();
            if !missing.is_empty() {
                menus.ask_groups(&app, missing);
            }
            let mut state = app.state();
            state.awaited -= 1;
            if state.awaited == 0 {
                if app.actions.is_some() {
                    state.menus = state.gtk.bar();
                }
                menus.ctx.request_repaint();
            }
        };
        self.connection
            .call([&app.name, path, interface, member], args, taker);
    }

    fn ask_groups(self: &Arc<Self>, app: &Arc<App>, groups: Vec<u32>) {
        app.state().gtk.groups.extend(&groups);
        let args = Args::default().numbers(&groups);
        self.ask(
            app,
            [&app.path, GTK_MENUS, "Start"],
            args,
            |state, answer| {
                for menu in answer.first().map_or(&[][..], Value::list) {
                    if let [Value::Number(group), Value::Number(number), items] = menu.list() {
                        let items = items.list().to_vec();
                        state.gtk.menus.insert((*group, *number), items);
                    }
                }
            },
        );
    }

    pub fn changed(&self, signal: &Message) {
        let apps = self.apps();
        let apps = apps.iter().filter_map(Weak::upgrade);
        for app in apps.filter(|it| it.name == signal.sender && it.has(&signal.path)) {
            app.expire(&self.ctx);
        }
    }

    /// Whether the app still has to tell what is in a menu that opened.
    pub fn is_awaited(&self, Source(app): &Source) -> bool {
        let state = app.state();
        state.awaited > 0 || state.stale
    }

    /// Some apps fill a menu only when it opens. This also fills the menus in it.
    pub fn open(self: &Arc<Self>, Source(app): &Source, menu: Option<&Remote>, items: &[Item]) {
        let inner = items.iter().filter_map(|it| match it {
            Item::Menu(menu) => menu.remote.as_ref(),
            _ => None,
        });
        for menu in menu.into_iter().chain(inner) {
            if let Remote::Canonical(id) = menu {
                let args = Args::default().signed(*id);
                let to = [&*app.path, CANONICAL, "AboutToShow"];
                self.ask(app, to, args, |state, answer| {
                    state.stale |= answer.first().and_then(Value::number) == Some(1);
                });
            }
        }
        match menu {
            Some(Remote::Canonical(id)) => self.event(app, *id, "opened"),
            Some(Remote::Gtk { action, .. }) => {
                if let Some((path, name)) = app.find(action) {
                    let args = Args::default().text(name);
                    let args = args.variant(b'b', &Value::Number(1)).no_options();
                    self.tell(app, [path, GTK_ACTIONS, "SetState"], args);
                }
            }
            None => {}
        }
    }

    pub fn choose(&self, Source(app): &Source, command: &Remote) {
        match command {
            Remote::Canonical(id) => self.event(app, *id, "clicked"),
            Remote::Gtk { action, target } => {
                if let Some((path, name)) = app.find(action) {
                    let target = target.as_ref().map(|(kind, value)| (*kind, value));
                    let args = Args::default().text(name).variants(target).no_options();
                    self.tell(app, [path, GTK_ACTIONS, "Activate"], args);
                }
            }
        }
    }

    fn event(&self, app: &App, id: i32, event: &str) {
        let args = Args::default().signed(id).text(event);
        let args = args.variant(b's', &Value::Text(String::new())).number(0);
        self.tell(app, [&app.path, CANONICAL, "Event"], args);
    }

    /// Without waiting: an app may answer only once the dialog it opened is closed.
    fn tell(&self, app: &App, [path, interface, member]: [&str; 3], args: Args) {
        self.connection
            .call([&app.name, path, interface, member], args, |_| {});
    }
}

/// Look something up in a dictionary.
pub fn get<'a>(dictionary: &'a Value, name: &str) -> Option<&'a Value> {
    dictionary.list().iter().find_map(|it| match it.list() {
        [key, value] if key.text() == Some(name) => Some(value),
        _ => None,
    })
}

/// What a menu bar shows. A command in it becomes a menu.
fn bar(items: Vec<Item>) -> Vec<Menu> {
    let mut menus: Vec<Menu> = Vec::new();
    for item in items {
        let menu = match item {
            Item::Line => continue,
            Item::Menu(menu) => menu,
            Item::Command(command) => Menu {
                title: command.title.clone(),
                items: vec![Item::Command(command)],
                remote: None,
            },
        };
        // GTK 3 tells the menus of some apps twice.
        if !menus.iter().any(|it| it.title == menu.title) {
            menus.push(menu);
        }
    }
    menus
}

/// No lines next to each other or at the ends.
fn tidy(mut items: Vec<Item>) -> Vec<Item> {
    items.dedup_by(|a, b| *a == Item::Line && *b == Item::Line);
    if items.last() == Some(&Item::Line) {
        items.pop();
    }
    if items.first() == Some(&Item::Line) {
        items.remove(0);
    }
    items
}

/// Without the underscore before the letter that chooses it. Some languages add that letter in
/// parentheses.
fn title(label: &str) -> String {
    let mut title = String::new();
    let mut rest = label;
    while let Some((before, after)) = rest.split_once('_') {
        title += before;
        let mut letters = after.chars();
        let letter = letters.next();
        if title.ends_with('(') && letters.next() == Some(')') {
            title.pop();
            title.truncate(title.trim_end().len());
            rest = letters.as_str();
        } else {
            title.extend(letter);
            rest = after.strip_prefix(|_| true).unwrap_or_default();
        }
    }
    title += rest;
    title.chars().take(LONGEST_TITLE).collect()
}

/// Such as "Ctrl+Shift+N", from the names of X11 or GTK.
fn keys<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let mut keys: Vec<_> = names.map(key).collect();
    let modifiers = ["Ctrl", "Alt", "Shift", "Super"];
    keys.sort_by_key(|key| modifiers.iter().position(|it| it == key).unwrap_or(9));
    keys.join("+")
}

fn key(name: &str) -> String {
    let name = match name {
        "Control" | "Primary" => "Ctrl",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "backslash" => "\\",
        "semicolon" => ";",
        "equal" => "=",
        "question" => "?",
        "bracketleft" => "[",
        "bracketright" => "]",
        name => name,
    };
    let mut letters = name.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect::<String>().replace('_', " ")
}

/// From `(ia{sv}av)`.
fn canonical(item: &Value) -> Option<Item> {
    let [Value::Number(id), properties, children] = item.list() else {
        return None;
    };
    let text = |name: &str| get(properties, name).and_then(Value::text);
    let number = |name: &str| get(properties, name).and_then(Value::number);
    if number("visible") == Some(0) {
        return None;
    }
    if text("type") == Some("separator") {
        return Some(Item::Line);
    }
    let title = title(text("label").unwrap_or_default());
    let remote = Some(Remote::Canonical(*id as i32));
    if text("children-display") == Some("submenu") || !children.list().is_empty() {
        return Some(Item::Menu(Menu {
            title,
            items: tidy(children.list().iter().filter_map(canonical).collect()),
            remote,
        }));
    }
    let shortcut = get(properties, "shortcut").and_then(|it| it.list().first());
    let shortcut = shortcut.map_or(&[][..], Value::list).iter();
    Some(Item::Command(Command {
        title,
        keys: keys(shortcut.filter_map(Value::text)),
        disabled: number("enabled") == Some(0),
        checked: number("toggle-state") == Some(1),
        remote,
    }))
}

/// The menu an item of GTK's leads to.
fn link(item: &Value, name: &str) -> Option<(i64, i64)> {
    match get(item, name)?.list() {
        [group, number] => Some((group.number()?, number.number()?)),
        _ => None,
    }
}

impl Gtk {
    /// From `a{s(bgav)}`.
    fn add_actions(&mut self, prefix: &str, answer: &[Value]) {
        for action in answer.first().map_or(&[][..], Value::list) {
            let [Value::Text(name), description] = action.list() else {
                continue;
            };
            let [enabled, wants, state] = description.list() else {
                continue;
            };
            let action = Action {
                enabled: enabled.number() == Some(1),
                wants: wants.text().and_then(|it| it.bytes().next()),
                state: state.list().first().cloned(),
            };
            self.actions.insert(format!("{prefix}.{name}"), action);
        }
    }

    /// Those that menus we know lead to.
    fn missing_groups(&self) -> Vec<u32> {
        let items = self.menus.values().flatten();
        let links = items.flat_map(|it| [link(it, ":submenu"), link(it, ":section")]);
        let groups = links.flatten().map(|(group, _)| group as u32);
        let missing: HashSet<_> = groups.filter(|it| !self.groups.contains(it)).collect();
        let room = MOST_ITEMS.saturating_sub(self.groups.len());
        missing.into_iter().take(room).collect()
    }

    fn bar(&self) -> Vec<Menu> {
        bar(self.items((0, 0), 0, &mut MOST_ITEMS.clone()))
    }

    fn items(&self, menu: (i64, i64), depth: usize, room: &mut usize) -> Vec<Item> {
        let mut items = Vec::new();
        for item in self.menus.get(&menu).into_iter().flatten() {
            if depth == DEEPEST || *room == 0 {
                break;
            }
            *room -= 1;
            if let Some(section) = link(item, ":section") {
                items.push(Item::Line);
                items.extend(self.items(section, depth + 1, room));
                items.push(Item::Line);
            } else {
                items.extend(self.item(item, depth, room));
            }
        }
        tidy(items)
    }

    fn item(&self, item: &Value, depth: usize, room: &mut usize) -> Option<Item> {
        let text = |name: &str| get(item, name).and_then(Value::text);
        let title = title(text("label")?);
        if let Some(menu) = link(item, ":submenu") {
            return Some(Item::Menu(Menu {
                title,
                items: self.items(menu, depth + 1, room),
                remote: text("submenu-action").map(|action| Remote::Gtk {
                    action: action.into(),
                    target: None,
                }),
            }));
        }
        let name = text("action").unwrap_or_default();
        let action = self.actions.get(name);
        let wants = action.and_then(|it| it.wants);
        let target = get(item, "target");
        let disabled = !action.is_some_and(|it| it.enabled)
            || wants.is_some() != target.is_some()
            || wants.is_some_and(|it| !VARIANTS.contains(&it));
        let hidden = match text("hidden-when") {
            Some("action-missing") => action.is_none(),
            Some("action-disabled") => disabled,
            _ => false,
        };
        if hidden {
            return None;
        }
        let accelerator = text("accel").unwrap_or_default().split(['<', '>']);
        let state = action.and_then(|it| it.state.as_ref());
        Some(Item::Command(Command {
            title,
            keys: keys(accelerator.filter(|it| !it.is_empty())),
            disabled,
            checked: state.is_some_and(|it| *it == *target.unwrap_or(&Value::Number(1))),
            remote: Some(Remote::Gtk {
                action: name.into(),
                target: wants.zip(target.cloned()),
            }),
        }))
    }
}
