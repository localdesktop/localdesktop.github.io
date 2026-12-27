//! Agents that use the desktop, on a screen of their own or with the user's mouse and keyboard.

mod mcp;
mod screen;
mod tools;

use std::{
    cell::RefCell,
    fs::{remove_dir_all, remove_file, File},
    iter::successors,
    path::PathBuf,
    rc::Rc,
    sync::mpsc::{channel, Receiver, SyncSender, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use egui::{Color32, ColorImage, Event, Pos2, Rect, Vec2};
use serde::Deserialize;
use wayland_server::protocol::wl_pointer::AxisSource;

pub use self::{mcp::connect, screen::OwnScreen};
use self::{mcp::Message, screen::end_programs};
use super::{
    capture::View,
    gestures::Gesture,
    keys::ESCAPE,
    processes::parent,
    server::{input_type, Program, Screen, Server},
    shell::{theme::ACCENTS, Action},
    typing::write,
    windows::{Content, Grab, Target, WindowId},
    Desktop, Over, REACH,
};
use crate::{
    android::{
        app::event_loop::{wake, WindowEvent},
        utils::application_context::get_application_context,
    },
    core::config::arch_fs_root,
};

/// How long the user must do nothing before an agent goes on.
const IDLE: Duration = Duration::from_secs(5);
/// How long an agent waits for the user, or for another agent.
const PATIENCE: Duration = Duration::from_secs(30);
/// Nothing changes anymore once nothing did for the first time, or the second is over.
const QUIET: Duration = Duration::from_millis(400);
const LONGEST_NOISE: Duration = Duration::from_secs(2);
/// Between places on the way of the pointer.
const FRAME: Duration = Duration::from_millis(16);

const STOPPED: &str = "The user stopped you. Don't retry, ask them.";
const TAKEN: &str = "The user took the mouse. Look again before you go on.";
const BUSY: &str = "The user is busy. Look again later, or use your own screen.";
const HIDDEN: &str = "Another Android app covers the user's screen. Use your own screen.";
const FORBIDDEN: &str =
    "The user doesn't let agents use their screen. Don't retry, ask them, or use your own screen.";
const UNANSWERED: &str =
    "The user hasn't answered the question on their screen yet. Tell them about it, and try again.";
const PRIVATE: &str = "Agents may not use this window: it is the desktop's settings or terminal, \
                       or belongs to the program that you run in.";
const PASSWORD: &str = "This field is for a password. Ask the user to type it.";

/// Where to work.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    /// A screen that only this agent has.
    #[default]
    Own,
    /// What the user sees, with their mouse and keyboard.
    User,
}

/// What the thread of a connection has for the main thread.
#[derive(Clone, Debug)]
pub enum Ask {
    /// The name of an agent, its process, and where answers go. This comes first.
    Meet(String, i32, SyncSender<Message>),
    On(Place, Wish),
    /// The call is over.
    End,
    /// The agent is gone.
    Leave,
}

#[derive(Clone, Debug)]
pub enum Wish {
    /// Before all others of a call.
    Begin,
    /// The same if it uses the mouse or the keyboard, and when the picture was taken that it
    /// relies on.
    BeginToAct(Option<Instant>),
    /// A picture of the monitor with this name, or of the one with the pointer.
    Look(Option<String>),
    Do(Do),
    /// Wait until nothing changes anymore.
    Quiet,
    /// Wait for a window with this in its title.
    Titled(String, Instant),
    /// Wait for a window that opens during the call.
    Opened(Instant),
    Resize([i32; 2]),
    /// Copy this, or tell what is copied.
    Copy(Option<String>),
}

#[derive(Clone, Debug)]
pub enum Do {
    Move(Pos2),
    Button(u32, bool),
    Keys(String, bool),
    Scroll(Vec2),
    Pinch(f32),
    Type(String),
    Raise(WindowId),
    Close(WindowId),
}

#[derive(Debug)]
pub enum Answer {
    Done,
    Seen(Box<Seen>),
    Text(String),
    /// The screen isn't as in the picture anymore.
    Old,
    /// No window came in time.
    Late,
    /// This program of the agent ended.
    Ended(usize),
    /// Why not.
    No(String),
    /// There are no more answers for this call.
    Over,
}

#[derive(Debug)]
pub struct Seen {
    pub image: ColorImage,
    /// The upper left corner among all screens, in points, and the pixels per point.
    pub corner: Pos2,
    pub scale: f32,
    /// What there is to say about each, and where it is, if it is in the picture.
    pub windows: Vec<(String, Option<Rect>)>,
    pub at: Instant,
}

enum Reply {
    Now(Answer),
    /// Ask again then, or when something happened.
    Later(Option<Instant>),
}

use Reply::{Later, Now};

fn no(why: impl Into<String>) -> Reply {
    Now(Answer::No(why.into()))
}

/// Whether an agent may use the user's screen.
#[derive(Clone, Copy, PartialEq)]
pub enum Access {
    /// It didn't ask.
    None,
    /// The user is asked since then.
    Asked(Instant),
    /// Until the agent is gone.
    Allowed,
    /// It may do nothing at all.
    Stopped,
}

pub struct Agent {
    pub id: u32,
    pub name: String,
    pub color: Color32,
    /// The processes it runs in.
    parents: Vec<i32>,
    answers: SyncSender<Message>,
    pub access: Access,
    pub screen: Option<Rc<RefCell<OwnScreen>>>,
    /// What it waits for, and since when.
    ask: Option<(Ask, Instant)>,
    /// During a call: the last window that opened before.
    called: Option<WindowId>,
    /// Where the pointer came from, and when.
    motion: Option<(Pos2, Instant)>,
    /// The answer to what it asks now, from another thread.
    answer: Option<Receiver<Answer>>,
}

/// An agent has the mouse, until the user does something.
pub struct Turn {
    pub agent: u32,
    /// When it clicked last.
    pub clicked: Option<Instant>,
    /// What the user had: the pointer, the mouse and the window with the keys.
    pointer: Pos2,
    mouse: Pos2,
    focus: Option<WindowId>,
}

pub struct Agents {
    pub all: Vec<Agent>,
    pub turn: Option<Turn>,
    /// The switch in the settings.
    pub may_ask: bool,
    /// The user stopped one, so none may ask until they let them.
    pub is_off: bool,
    /// The user has the menu of a sign open.
    pub menu_open: bool,
    /// When the user did something last.
    user_at: Option<Instant>,
}

/// It is there if agents may not ask. Linux programs don't look here.
fn switch() -> PathBuf {
    get_application_context().data_dir.join("agents-off")
}

impl Default for Agents {
    fn default() -> Self {
        Self {
            all: Vec::new(),
            turn: None,
            may_ask: !switch().exists(),
            is_off: false,
            menu_open: false,
            user_at: None,
        }
    }
}

impl Agent {
    /// For another thread, with the answer to what the agent asks now. It comes to nothing once the
    /// call is over.
    fn answer_later(&mut self) -> impl FnOnce(Answer) + Send + 'static {
        let (sender, answer) = channel();
        self.answer = Some(answer);
        move |answer| {
            let _ = sender.send(answer);
            wake();
        }
    }
}

impl Agents {
    pub fn set_may_ask(&mut self, may_ask: bool) {
        self.may_ask = may_ask;
        let done = match may_ask {
            true => remove_file(switch()),
            false => File::create(switch()).map(|_| ()),
        };
        if let Err(error) = done {
            log::error!("Failed to remember whether agents may ask: {error}");
        }
    }

    pub fn find(&mut self, id: u32) -> Option<&mut Agent> {
        self.all.iter_mut().find(|it| it.id == id)
    }

    pub fn asking(&self) -> Option<&Agent> {
        let mut all = self.all.iter();
        all.find(|it| matches!(it.access, Access::Asked(_)))
    }

    /// The user says yes or no to its question.
    pub fn allow(&mut self, id: u32, yes: bool) {
        self.is_off |= !yes;
        if let Some(agent) = self.find(id) {
            agent.access = if yes { Access::Allowed } else { Access::None };
        }
    }

    pub fn stop(&mut self, id: u32) {
        self.is_off = true;
        if let Some(agent) = self.find(id) {
            agent.access = Access::Stopped;
        }
    }

    pub fn let_ask_again(&mut self) {
        self.is_off = false;
        let stopped = self.all.iter_mut();
        let stopped = stopped.filter(|it| it.access == Access::Stopped);
        stopped.for_each(|it| it.access = Access::None);
    }
}

/// What uses a screen. The user's has more to it than that of an agent.
pub(super) trait Hands {
    fn server(&mut self) -> &mut Server;
    fn move_to(&mut self, at: Pos2);
    fn button(&mut self, button: u32, pressed: bool);
    fn key(&mut self, scancode: u32, pressed: bool);
    /// In steps of the wheel.
    fn scroll(&mut self, by: Vec2);
    fn pinch(&mut self, by: f32);
    /// Where text goes if something of ours has the keys.
    fn ours(&mut self) -> Option<&mut Vec<Event>>;

    fn press_keys(&mut self, keys: &[u32]) {
        keys.iter().for_each(|it| self.key(*it, true));
        keys.iter().rev().for_each(|it| self.key(*it, false));
    }
}

impl Hands for Desktop {
    fn server(&mut self) -> &mut Server {
        &mut self.server
    }

    fn move_to(&mut self, at: Pos2) {
        self.move_to(at);
        self.shell.repaint();
    }

    fn button(&mut self, button: u32, pressed: bool) {
        self.button(button, pressed);
        if let Some(turn) = self.shell.shared.agents.turn.as_mut().filter(|_| pressed) {
            turn.clicked = Some(Instant::now());
            self.shell.repaint();
        }
    }

    fn key(&mut self, scancode: u32, pressed: bool) {
        self.key(scancode, pressed);
    }

    fn scroll(&mut self, by: Vec2) {
        self.scroll(AxisSource::Wheel, by);
    }

    fn pinch(&mut self, by: f32) {
        self.gesture(Gesture::Pinch(by));
        self.server.end_pinch();
    }

    fn ours(&mut self) -> Option<&mut Vec<Event>> {
        let ours = self.shell.takes_keys(&self.server);
        ours.then_some(&mut self.shell.events)
    }
}

/// `glides`: the pointer takes its time, for the user to follow.
fn carry_out(
    hands: &mut impl Hands,
    motion: &mut Option<(Pos2, Instant)>,
    what: &Do,
    glides: bool,
) -> Reply {
    match what {
        Do::Move(to) => {
            let seat = &hands.server().seat;
            // Or nothing could be dragged.
            if glides || !seat.buttons.is_empty() {
                let (from, since) = *motion.get_or_insert((seat.pointer, Instant::now()));
                let time = (from.distance(*to) / 3000.0).clamp(0.2, 0.45);
                let part = since.elapsed().as_secs_f32() / time;
                if part < 1.0 {
                    let part = part * part * (3.0 - 2.0 * part);
                    hands.move_to(from.lerp(*to, part));
                    return Later(Some(Instant::now() + FRAME));
                }
            }
            *motion = None;
            hands.move_to(*to);
        }
        Do::Button(button, pressed) => hands.button(*button, *pressed),
        Do::Scroll(by) => hands.scroll(*by),
        Do::Pinch(by) => hands.pinch(*by),
        Do::Keys(names, pressed) => {
            let Some(mut keys) = hands.server().seat.keyboard.named(names) else {
                return no(format!("There are no keys \"{names}\"."));
            };
            if !pressed {
                keys.reverse();
            }
            keys.into_iter().for_each(|it| hands.key(it, *pressed));
        }
        Do::Type(text) => {
            let missing = write(hands, "", text);
            if !missing.is_empty() {
                return no(format!(
                    "No key types these: {missing}. Use `clipboard`, and paste."
                ));
            }
        }
        Do::Raise(id) | Do::Close(id) => {
            let server = hands.server();
            if server.find(*id).is_none() {
                return no(format!("There is no window {id}."));
            }
            match what {
                Do::Raise(_) => server.raise(*id),
                _ => server.close(*id),
            }
        }
    }
    Now(Answer::Done)
}

/// The front one first.
fn list(server: &Server, screen: &Screen) -> Vec<(String, Option<Rect>)> {
    let windows = server.windows.iter().rev().filter(|it| it.mapped);
    let all = windows.map(|window| {
        let mut text = format!("{} {} \"{}\"", window.id, window.app_id, window.title());
        let is_there = window.is_shown(server) && window.screen == screen.id;
        if server.focus == Some(window.id) {
            text += ", has the keys";
        }
        if server.hangs(window) {
            text += ", doesn't respond";
        }
        if window.minimized {
            text += ", minimized";
        } else if !is_there {
            let (monitor, space) = (&server.screen(window.screen).name, window.space + 1);
            text += &format!(", on virtual desktop {space} of {monitor}");
        }
        (text, is_there.then(|| window.frame_rect(server)))
    });
    all.collect()
}

impl Desktop {
    /// See `AppUserEvent::Agent`.
    pub fn on_agent(&mut self, id: u32, ask: Ask) {
        let settings = &self.shell.shared.settings;
        let agents = &mut self.shell.shared.agents;
        match ask {
            Ask::Meet(name, process, answers) => {
                let own = settings.accent().0;
                let mut colors = ACCENTS.iter().filter(|it| it.0 != own).cycle();
                let color = colors.nth(id as usize).map_or(Color32::GRAY, |it| it.1);
                agents.all.push(Agent {
                    id,
                    name,
                    color,
                    parents: successors(Some(process), |it| parent(*it)).collect(),
                    answers,
                    access: Access::None,
                    screen: None,
                    ask: None,
                    called: None,
                    motion: None,
                    answer: None,
                });
            }
            Ask::Leave => {
                let index = agents.all.iter().position(|it| it.id == id);
                if let Some(mut agent) = index.map(|it| agents.all.remove(it)) {
                    self.dismiss(&mut agent);
                }
                self.shell.repaint();
                let folder = format!("{}{}", arch_fs_root(), mcp::folder(id));
                thread::spawn(move || remove_dir_all(folder));
            }
            ask => {
                if let Some(agent) = agents.find(id) {
                    agent.ask = Some((ask, Instant::now()));
                }
            }
        }
    }

    /// Take the mouse and the screen away from it.
    fn dismiss(&mut self, agent: &mut Agent) {
        let turn = &mut self.shell.shared.agents.turn;
        if let Some(turn) = turn.take_if(|it| it.agent == agent.id) {
            self.end_turn(turn, false);
        }
        if let Some(screen) = agent.screen.take() {
            screen.borrow_mut().end(&mut self.server);
            self.shell.repaint();
            let id = agent.id;
            thread::spawn(move || end_programs(id));
        }
    }

    /// Answer agents. Returns when to do it again, if nothing else happens.
    pub(super) fn serve_agents(&mut self) -> Option<Instant> {
        let mut next = Vec::new();
        for index in 0..self.shell.shared.agents.all.len() {
            let mut agent = self.shell.shared.agents.all.remove(index);
            if agent.access == Access::Stopped {
                self.dismiss(&mut agent);
            }
            if let Some((ask, since)) = agent.ask.take() {
                match self.reply(&mut agent, &ask, since) {
                    Now(answer) => _ = agent.answers.try_send(Message::Answer(answer)),
                    Later(at) => {
                        agent.ask = Some((ask, since));
                        next.extend(at);
                    }
                }
            }
            if let Some(screen) = &agent.screen {
                let mut screen = screen.borrow_mut();
                let is_used = agent.called.is_some();
                let is_watched = screen.is_watched(&self.server, self.shell.shows_all_windows());
                let (server, renderer) = (&mut self.server, &mut self.renderer);
                next.extend(screen.idle(server, renderer, is_used, is_watched));
                if is_watched && std::mem::take(&mut screen.is_stale) {
                    self.shell.repaint();
                }
            }
            self.shell.shared.agents.all.insert(index, agent);
        }
        next.into_iter().min()
    }

    fn reply(&mut self, agent: &mut Agent, ask: &Ask, since: Instant) -> Reply {
        let agents = &self.shell.shared.agents;
        let turn = agents.turn.as_ref().filter(|it| it.agent == agent.id);
        let Ask::On(place, wish) = ask else {
            if turn.is_some() {
                self.release_held();
            }
            if let Some(screen) = &agent.screen {
                screen.borrow_mut().release();
            }
            (agent.called, agent.motion, agent.answer) = (None, None, None);
            return Now(Answer::Over);
        };
        let begins = matches!(wish, Wish::Begin | Wish::BeginToAct(_));
        let has_it = match place {
            Place::Own => agent.screen.is_some(),
            Place::User => agent.access == Access::Allowed,
        };
        // The user can also stop it and let it ask again, all in one call.
        if agent.access == Access::Stopped || !begins && !has_it {
            return no(STOPPED);
        }
        if *place == Place::User {
            if !self.renderer.is_showing() {
                return no(HIDDEN);
            }
            if !agents.may_ask || agents.is_off && agent.access != Access::Allowed {
                return no(FORBIDDEN);
            }
            // Or it could press the buttons.
            if self.asks_user() && agent.called.is_some() {
                return Later(None);
            }
        }
        if let Some(answer) = &agent.answer {
            let answer = match answer.try_recv() {
                Err(TryRecvError::Empty) => return Later(None),
                answer => answer.unwrap_or_else(|_| Answer::No("That didn't work.".into())),
            };
            agent.answer = None;
            return Now(answer);
        }
        match (place, wish) {
            (Place::Own, _) if begins => return self.give_screen(agent),
            (Place::User, _) if begins => return self.let_in(agent, since, wish),
            (Place::User, Wish::Do(_)) if turn.is_none() => return no(TAKEN),
            (Place::User, Wish::Do(what)) => {
                return match self.refuses(&agent.parents, what) {
                    Some(why) => no(why),
                    None => carry_out(self, &mut agent.motion, what, true),
                };
            }
            _ => {}
        }
        let own = agent.screen.clone().filter(|_| *place == Place::Own);
        let mut own = own.as_ref().map(|it| it.borrow_mut());
        if let Wish::Look(monitor) = wish {
            return self.look(agent, own.as_deref(), monitor.as_deref());
        }
        if let Some(own) = &mut own {
            match wish {
                Wish::Do(what) => return carry_out(&mut **own, &mut agent.motion, what, false),
                Wish::Resize(size) => {
                    own.resize(*size);
                    return Now(Answer::Done);
                }
                _ => {}
            }
        }
        let server = match &mut own {
            Some(own) => &mut own.server,
            None => &mut self.server,
        };
        let mut windows = server.windows.iter().filter(|it| it.mapped);
        let or_late = |found: bool, until: Instant, late: Answer| match found {
            true => Now(Answer::Done),
            false if until <= Instant::now() => Now(late),
            false => Later(Some(until)),
        };
        match wish {
            Wish::Quiet => {
                let at = (server.changed_at + QUIET).min(since + LONGEST_NOISE);
                or_late(false, at, Answer::Done)
            }
            Wish::Titled(title, until) => {
                let title = title.to_lowercase();
                let found = windows.any(|it| it.title().to_lowercase().contains(&title));
                let none = Answer::No("There is no such window.".into());
                or_late(found, *until, none)
            }
            Wish::Opened(until) => {
                let found = windows.any(|it| Some(it.id) > agent.called);
                or_late(found, *until, Answer::Late)
            }
            Wish::Copy(Some(text)) => {
                server.select(Some(text.clone().into()));
                Now(Answer::Done)
            }
            _ => {
                let selection = server.data.selection.as_ref();
                let text = selection.and_then(|it| Some((it, it.text_type()?)));
                let Some((selection, kind)) = text else {
                    return Now(Answer::Text(String::new()));
                };
                let answer = agent.answer_later();
                selection.read(kind, 1 << 20, move |content| {
                    answer(Answer::Text(String::from_utf8_lossy(&content).into_owned()));
                });
                Later(None)
            }
        }
    }

    fn give_screen(&mut self, agent: &mut Agent) -> Reply {
        if let Some(screen) = &agent.screen {
            agent.called = Some(screen.borrow().server.last_window);
        } else {
            let settings = &self.shell.shared.settings;
            let screen = match OwnScreen::new(agent.id, &agent.name, agent.color, settings) {
                Ok(screen) => screen,
                Err(error) => return no(format!("There is no screen for you: {error}")),
            };
            agent.screen = Some(Rc::new(RefCell::new(screen)));
            let title = format!("{} works on its own screen", agent.name);
            let show = vec![("Show", Action::ShowAgent(agent.id))];
            self.shell.notices.tell(&self.shell.ctx, title, show);
            self.shell.repaint();
            agent.called = Some(0);
        }
        Now(Answer::Done)
    }

    /// Whether a call that begins with this may use the user's screen now.
    fn let_in(&mut self, agent: &mut Agent, since: Instant, wish: &Wish) -> Reply {
        let end = since + PATIENCE;
        let wait = |until: Instant, why: &str| match end <= Instant::now() {
            true => no(why),
            false => Later(Some(until.min(end))),
        };
        if self.asks_user() {
            return wait(end, BUSY);
        }
        let agents = &mut self.shell.shared.agents;
        if agent.access != Access::Allowed {
            if agent.access == Access::None {
                agent.access = Access::Asked(Instant::now());
                self.shell.repaint();
            }
            return wait(end, UNANSWERED);
        }
        if let Wish::BeginToAct(seen) = wish {
            if seen.is_some() && *seen < agents.user_at {
                return Now(Answer::Old);
            }
            let free = agents.user_at.map(|it| it + IDLE);
            if let Some(free) = free.filter(|it| *it > Instant::now()) {
                return wait(free, BUSY);
            }
            let holder = agents.turn.as_ref().map(|it| it.agent);
            let mut others = agents.all.iter();
            if others.any(|it| Some(it.id) == holder && it.called.is_some()) {
                return wait(end, BUSY);
            }
            if holder.is_none() {
                egui::Popup::close_all(&self.shell.ctx);
            }
            // The user hasn't been there since the one before.
            let turn = agents.turn.get_or_insert_with(|| Turn {
                agent: agent.id,
                clicked: None,
                pointer: self.server.seat.pointer,
                mouse: self.mouse,
                focus: self.server.focus,
            });
            turn.agent = agent.id;
            self.shell.repaint();
        }
        agent.called = Some(self.server.last_window);
        Now(Answer::Done)
    }

    fn look(&mut self, agent: &mut Agent, own: Option<&OwnScreen>, name: Option<&str>) -> Reply {
        let server = own.map_or(&self.server, |it| &it.server);
        let found = match name {
            Some(name) => server.screens.iter().find(|it| it.name == name),
            None => Some(server.pointer_screen()),
        };
        let Some(screen) = found.cloned() else {
            let names: Vec<_> = server.screens.iter().map(|it| &*it.name).collect();
            return no(format!("The monitors are: {}.", names.join(", ")));
        };
        let windows = list(server, &screen);
        let shot = match own {
            Some(own) => Some(own.shoot(&mut self.renderer)),
            None => self.shoot(View::Screen(screen.id), f32::INFINITY, None),
        };
        let Some(shot) = shot else {
            return no("There is no picture.");
        };
        let (answer, at) = (agent.answer_later(), Instant::now());
        self.renderer.develop(shot, move |picture| {
            answer(Answer::Seen(Box::new(Seen {
                image: picture.image(),
                corner: screen.origin,
                scale: screen.scale,
                windows,
                at,
            })));
        });
        Later(None)
    }

    /// The user has to choose something first, which no agent may do for them.
    fn asks_user(&self) -> bool {
        let agents = &self.shell.shared.agents;
        agents.menu_open || agents.asking().is_some() || self.shell.picker.is_some()
    }

    /// Why an agent that runs in these processes may not do this on the user's screen.
    fn refuses(&self, parents: &[i32], what: &Do) -> Option<&'static str> {
        let under = |at: Pos2| match self.server.target_at(at, REACH) {
            Target::Client(id, ..) | Target::Frame(id) if !self.shell.covers(at) => Some(id),
            _ => None,
        };
        let id = match what {
            Do::Button(_, false) | Do::Keys(_, false) => None,
            Do::Move(at) => under(*at),
            Do::Button(..) | Do::Scroll(_) | Do::Pinch(_) => under(self.server.seat.pointer),
            Do::Raise(id) | Do::Close(id) => Some(*id),
            Do::Keys(..) | Do::Type(_) => {
                let kind = self.field().map(|it| it.input_type);
                if matches!(kind, Some(input_type::PASSWORD | input_type::PIN)) {
                    return Some(PASSWORD);
                }
                self.server.focus.filter(|_| !self.shell.is_open())
            }
        };
        let window = self.server.find(id?)?;
        let is_private = match &window.content {
            Content::App(_) => matches!(&*window.app_id, "settings" | "terminal"),
            Content::Client(client) => {
                Program::of(&client.surface).is_some_and(|it| parents.contains(&it))
            }
        };
        is_private.then_some(PRIVATE)
    }

    /// Whether the desktop may press these keys for a menu, which may be an agent that clicks.
    pub(super) fn may_press(&self, keys: &str) -> bool {
        let agents = &self.shell.shared.agents;
        let turn = agents.turn.as_ref().map(|it| it.agent);
        let agent = agents.all.iter().find(|it| Some(it.id) == turn);
        let what = Do::Keys(keys.into(), true);
        agent.is_none_or(|it| self.refuses(&it.parents, &what).is_none())
    }

    /// The user comes first: an agent that has the mouse lets go. Returns whether the event does
    /// nothing else.
    pub(super) fn interrupt_agent(&mut self, event: &WindowEvent) -> bool {
        let turn = &self.shell.shared.agents.turn;
        match event {
            WindowEvent::Focused(true) => return false,
            // Android also sends these when windows change.
            WindowEvent::Pointer(event) if event.scroll == Vec2::ZERO => {
                let mouse = turn.as_ref().map_or(self.mouse, |it| it.mouse);
                let moved = match event.screen.map(|it| self.server.screen(it)) {
                    Some(screen) => mouse.distance(screen.origin + event.at / screen.scale) > 1.0,
                    None => event.at != Vec2::ZERO,
                };
                if !moved && event.buttons == self.mouse_buttons {
                    return turn.is_some();
                }
            }
            _ => {}
        }
        let types = matches!(event, WindowEvent::Key { .. } | WindowEvent::Back);
        let stops = match event {
            WindowEvent::Key { scancode, pressed } => *scancode == ESCAPE && *pressed,
            event => matches!(event, WindowEvent::Back),
        };
        let agent = self.user_came(types).filter(|_| stops);
        if let Some(agent) = agent {
            self.shell.shared.agents.stop(agent);
        }
        agent.is_some()
    }

    /// The user does something. Returns the agent that had the mouse until now.
    pub(super) fn user_came(&mut self, types: bool) -> Option<u32> {
        let agents = &mut self.shell.shared.agents;
        agents.user_at = Some(Instant::now());
        let turn = agents.turn.take()?;
        let agent = turn.agent;
        self.end_turn(turn, types);
        Some(agent)
    }

    /// Give the mouse back as it was, and the keys if the user types.
    fn end_turn(&mut self, turn: Turn, types: bool) {
        // The window that it moves stays where it is.
        if let Some(Grab::Move { snap, .. }) = &mut self.server.grab {
            *snap = None;
        }
        self.shell.events.push(Event::PointerGone);
        self.release_held();
        let focus = turn
            .focus
            .filter(|_| types && turn.focus != self.server.focus);
        if let Some(window) = focus.filter(|it| self.server.find(*it).is_some()) {
            self.server.raise(window);
        }
        if self.shell.has_mouse() || self.has_pad() {
            self.move_to(turn.pointer);
            self.mouse = turn.mouse;
        } else {
            self.server.hover(None);
            self.over = Over::Nothing;
        }
        self.shell.repaint();
    }
}
