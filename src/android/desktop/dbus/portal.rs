//! What apps ask of the desktop through `xdg-desktop-portal`: to share the screen in a call, and
//! for pictures and colors of it. The user is asked here. The portal of wlroots then brings what
//! they chose to PipeWire, with pictures from `server/capture.rs`.

use std::{
    collections::HashMap,
    fs::remove_file,
    path::Path,
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc::channel,
        Arc, Mutex, MutexGuard, PoisonError,
    },
    thread,
    time::Duration,
};

use egui::Color32;

use super::{
    menus::get,
    notify,
    wire::{Args, Connection, Field, Kind, Message, Value},
    Request,
};
use crate::{
    android::{
        desktop::session,
        proot::{account, desktops, setup::write_file},
    },
    core::config::arch_fs_root,
};

pub const PATH: &str = "/org/freedesktop/portal/desktop";
pub const SESSION: &str = "org.freedesktop.impl.portal.Session";
const SHARING: &str = "org.freedesktop.impl.portal.ScreenCast";
const SCREENSHOT: &str = "org.freedesktop.impl.portal.Screenshot";
const WLROOTS: &str = "org.freedesktop.impl.portal.desktop.wlr";

/// What can be shared.
pub const SCREEN: i64 = 1;
pub const WINDOW: i64 = 2;
/// How the pointer can be shared.
const HIDDEN: i64 = 1;
const IN_PICTURE: i64 = 2;

/// PipeWire runs this long after the last sharing: Chromium shares what the user chose again, right
/// after its own dialog.
const RESTS: Duration = Duration::from_secs(10);

/// What an app wants to share.
#[derive(Clone)]
struct Session {
    kinds: i64,
    pointer: i64,
    /// The choice it goes on with: see `Ask::share`.
    before: Option<String>,
    /// The portal of wlroots knows it, too.
    is_shared: bool,
}

pub struct Portal {
    connection: Arc<Connection>,
    /// By their paths.
    sessions: Mutex<HashMap<String, Session>>,
    /// How often the user ended a sharing. No app goes on with what it had before that.
    ended: AtomicU32,
}

impl Portal {
    pub fn new(connection: Arc<Connection>) -> Self {
        Self {
            connection,
            sessions: Mutex::default(),
            ended: AtomicU32::new(0),
        }
    }

    fn sessions(&self) -> MutexGuard<'_, HashMap<String, Session>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answer a call, unless only the user can.
    pub fn called(self: &Arc<Self>, call: Message) -> Option<Request> {
        let mut answer = Ok(Args::default().number(0).no_options());
        match &*call.member {
            "CreateSession" => {
                let session = Session {
                    kinds: SCREEN,
                    pointer: IN_PICTURE,
                    before: None,
                    is_shared: false,
                };
                self.sessions().insert(text(&call, 1).into(), session);
            }
            "SelectSources" => {
                if let Some(session) = self.sessions().get_mut(text(&call, 1)) {
                    session.kinds = option(&call, "types").unwrap_or(session.kinds);
                    session.pointer = option(&call, "cursor_mode").unwrap_or(session.pointer);
                    let before = call.args.last().and_then(|it| get(it, "restore_data"));
                    let ended = i64::from(self.ended.load(Ordering::Relaxed));
                    session.before = before.and_then(|it| match it.list() {
                        [_, Value::Number(it), Value::Text(choice)] if *it == ended => {
                            Some(choice.clone())
                        }
                        _ => None,
                    });
                }
            }
            "Start" | "Screenshot" | "PickColor" => {
                return Some(Request::Ask(Ask {
                    portal: self.clone(),
                    call,
                    results: Vec::new(),
                }));
            }
            "Close" => {
                let session = self.sessions().remove(&call.path);
                if session.is_some_and(|it| it.is_shared) {
                    let close = [WLROOTS, &call.path, SESSION, "Close"];
                    self.connection.call(close, Args::default(), |_| {});
                    self.rest();
                }
                self.connection.answer(&call, Ok(Args::default()));
                return Some(Request::Withdrawn(call.path));
            }
            "GetAll" => {
                let kinds = Value::Number(SCREEN | WINDOW);
                let pointers = Value::Number(HIDDEN | IN_PICTURE);
                let version = |it| ("version", "u", Value::Number(it));
                answer = Ok(Args::default().options(&match text(&call, 0) {
                    SHARING => vec![
                        version(4),
                        ("AvailableSourceTypes", "u", kinds),
                        ("AvailableCursorModes", "u", pointers),
                    ],
                    // From this one on the portal asks whether an app may take pictures.
                    SCREENSHOT => vec![version(2)],
                    _ => Vec::new(),
                }));
            }
            _ => answer = Err("org.freedesktop.DBus.Error.UnknownMethod"),
        }
        self.connection.answer(&call, answer);
        None
    }

    /// The portal of wlroots ended a session, so the app has to hear it from us.
    pub fn changed(self: &Arc<Self>, signal: &Message) {
        if signal.member == "Closed" && self.sessions().remove(&signal.path).is_some() {
            let fields = [
                (Field::Path, &*signal.path),
                (Field::Interface, SESSION),
                (Field::Member, "Closed"),
            ];
            self.connection
                .send(Kind::Signal, &fields, None, Args::default());
            self.ended.fetch_add(1, Ordering::Relaxed);
            self.rest();
        }
    }

    /// End PipeWire if nothing is shared anymore, and the others with it.
    fn rest(self: &Arc<Self>) {
        let portal = self.clone();
        thread::spawn(move || {
            thread::sleep(RESTS);
            if !portal.sessions().values().any(|it| it.is_shared) {
                let pid = runtime(PID);
                session::run(&format!("kill $(cat /{pid}); rm -f /{pid}"));
            }
        });
    }
}

fn text(call: &Message, at: usize) -> &str {
    let text = call.args.get(at).and_then(Value::text);
    text.unwrap_or_default()
}

fn option(call: &Message, name: &str) -> Option<i64> {
    get(call.args.last()?, name)?.number()
}

/// An app waits for an answer. It gets the results once this is dropped, or hears that the user
/// doesn't want it if there are none.
pub struct Ask {
    portal: Arc<Portal>,
    call: Message,
    results: Vec<(&'static str, &'static str, Value)>,
}

impl Ask {
    /// The method that was called.
    pub fn what(&self) -> &str {
        &self.call.member
    }

    /// Whether the user may choose what is in the picture.
    pub fn is_interactive(&self) -> bool {
        option(&self.call, "interactive") == Some(1)
    }

    /// Of a request or a session.
    pub fn has_path(&self, path: &str) -> bool {
        self.call.args.iter().any(|it| it.text() == Some(path))
    }

    fn session(&self) -> &str {
        text(&self.call, 1)
    }

    /// `SCREEN`, `WINDOW` or both.
    pub fn kinds(&self) -> i64 {
        let sessions = self.portal.sessions();
        sessions.get(self.session()).map_or(0, |it| it.kinds)
    }

    /// Whether the user chose this for the app already.
    pub fn goes_on_with(&self, choice: &str) -> bool {
        let sessions = self.portal.sessions();
        let session = sessions.get(self.session());
        session.is_some_and(|it| it.before.as_deref() == Some(choice))
    }

    /// The user shares a `SCREEN`: `Monitor: ` and its name, or a `WINDOW`: `Window: ` and its id.
    pub fn share(mut self, kind: i64, choice: String) {
        if let Some(session) = self.portal.sessions().get_mut(self.session()) {
            (session.kinds, session.is_shared) = (kind, true);
        }
        thread::spawn(move || {
            // All choices go through the same file.
            static ONE: Mutex<()> = Mutex::new(());
            let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
            write_file(&runtime(CHOICE), &choice, 0o644);
            if let Some(node) = self.start() {
                let about = vec![Value::Text("source_type".into()), Value::Number(kind)];
                let stream = vec![node, Value::List(vec![Value::List(about)])];
                let streams = Value::List(vec![Value::List(stream)]);
                let again = vec![
                    Value::Text("localdesktop".into()),
                    Value::Number(self.portal.ended.load(Ordering::Relaxed).into()),
                    Value::Text(choice),
                ];
                self.results.extend([
                    ("streams", "a(ua{sv})", streams),
                    // Only while the app runs: later, other windows have these ids.
                    ("persist_mode", "u", Value::Number(1)),
                    ("restore_data", "(suv)", Value::List(again)),
                ]);
                return;
            }
            // Its services may have started after the app gave up.
            self.portal.rest();
            if self.portal.sessions().contains_key(self.session()) {
                log::error!("Failed to share the screen");
                let _ = notify("The screen can't be shared", 0);
            }
        });
    }

    /// Have the portal of wlroots do all that the app asked us for. Returns the number of the
    /// stream in PipeWire.
    fn start(&self) -> Option<Value> {
        let mut results = Vec::new();
        for step in ["CreateSession", "SelectSources", "Start"] {
            let session = self.portal.sessions().get(self.session()).cloned()?;
            // It keeps this path for as long as it runs, so no two may be the same.
            let args = Args::default().object(text(&self.call, 0));
            let args = args.object(self.session()).text("");
            let args = match step {
                "Start" => args.text("").no_options(),
                _ => args.options(&[
                    ("types", "u", Value::Number(session.kinds)),
                    ("cursor_mode", "u", Value::Number(session.pointer)),
                ]),
            };
            let (sender, answer) = channel();
            let call = [WLROOTS, PATH, SHARING, step];
            self.portal.connection.call(call, args, move |answer| {
                let _ = sender.send(answer);
            });
            results = answer.recv().ok()??;
            if results.first() != Some(&Value::Number(0)) {
                return None;
            }
        }
        let stream = get(results.get(1)?, "streams")?.list().first()?;
        stream.list().first().cloned()
    }

    pub fn give_picture(mut self, path: &Path) {
        if let Ok(address) = reqwest::Url::from_file_path(path) {
            let address = Value::Text(address.into());
            self.results.push(("uri", "s", address));
        }
    }

    pub fn give_color(mut self, color: Color32) {
        let parts = [color.r(), color.g(), color.b()];
        let parts = parts.map(|it| Value::Real(f64::from(it) / 255.0));
        let parts = Value::List(parts.into());
        self.results.push(("color", "(ddd)", parts));
    }
}

impl Drop for Ask {
    fn drop(&mut self) {
        let args = Args::default().number(self.results.is_empty().into());
        let args = args.options(&self.results);
        self.portal.connection.answer(&self.call, Ok(args));
    }
}

const BACKEND: &str = "usr/share/xdg-desktop-portal/portals/localdesktop.portal";
/// What the portal of wlroots reads instead of asking, and how it starts.
const CHOICE: &str = "share.choice";
const SETTINGS: &str = "share.conf";
const START: &str = "share.sh";
/// The number of the process of PipeWire.
const PID: &str = "share.pid";

/// The path of a file that is gone with the desktop.
fn runtime(name: &str) -> String {
    let uid = account::current().map_or(0, |it| it.uid);
    format!("run/user/{uid}/{name}")
}

/// Before the bus starts.
pub fn install() {
    if desktops::chosen().command.is_some() {
        // It has a portal of its own, or takes the first one that it finds.
        let _ = remove_file(Path::new(arch_fs_root()).join(BACKEND));
        return;
    }
    write_file(
        BACKEND,
        format!("[portal]\nDBusName=io.github.localdesktop\nInterfaces={SHARING};{SCREENSHOT}\n"),
        0o644,
    );
    write_file(
        "usr/share/xdg-desktop-portal/localdesktop-portals.conf",
        format!("[preferred]\ndefault=gtk\n{SHARING}=localdesktop\n{SCREENSHOT}=localdesktop\n"),
        0o644,
    );
    let [choice, settings, start, pid] = [CHOICE, SETTINGS, START, PID].map(runtime);
    // Instead of the service in the package, which needs a PipeWire that runs all the time.
    write_file(
        &runtime(&format!("dbus-1/services/{WLROOTS}.service")),
        format!("[D-BUS Service]\nName={WLROOTS}\nExec=/bin/sh /{start}\n"),
        0o644,
    );
    write_file(
        &settings,
        format!(
            "[screencast]
max_fps=30
chooser_type=simple
chooser_cmd=cat /{choice}
"
        ),
        0o644,
    );
    // PipeWire holds the lock while it runs.
    write_file(
        &start,
        format!(
            "cd \"$XDG_RUNTIME_DIR\"
if flock -n pipewire-0.lock true; then
    rm -f pipewire-0
    pipewire &
    echo $! >/{pid}
    while kill -0 $! && ! [ -S pipewire-0 ]; do sleep 0.1; done
    wireplumber --profile policy &
fi
cd
exec /usr/lib/xdg-desktop-portal-wlr -c /{settings}
"
        ),
        0o644,
    );
}
