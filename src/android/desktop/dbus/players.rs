//! What plays music and videos in Linux: the players that speak MPRIS.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, MutexGuard, PoisonError,
};

use egui::Context;

use super::{
    menus::get,
    path,
    wire::{Args, Connection, Message, Value},
};

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// Without a player in Linux the media keys belong to Android. Another desktop always gets them.
static TAKES_KEYS: AtomicBool = AtomicBool::new(true);

pub fn takes_media_keys() -> bool {
    TAKES_KEYS.load(Ordering::Relaxed)
}

#[derive(Clone, PartialEq)]
pub struct Player {
    /// Its address on the bus.
    app: String,
    pub plays: bool,
    pub title: String,
    pub artist: String,
    pub picture: Option<String>,
    pub has_previous: bool,
    pub has_next: bool,
}

pub struct Players {
    connection: Arc<Connection>,
    ctx: Context,
    /// The one that played last is the last.
    all: Mutex<Vec<Player>>,
}

impl Players {
    pub fn new(connection: Arc<Connection>, ctx: Context) -> Self {
        Self {
            connection,
            ctx,
            all: Mutex::default(),
        }
    }

    /// The bus is new, and nobody plays yet.
    pub fn watch(&self) {
        self.change(Vec::clear);
        let players = "member='NameOwnerChanged',arg0namespace='org.mpris.MediaPlayer2'";
        let changes = format!("path='{PATH}',interface='{PROPERTIES}'");
        for rule in [players, &changes] {
            let rule = Args::default().text(&format!("type='signal',{rule}"));
            self.connection.call_bus("AddMatch", rule);
        }
    }

    fn all(&self) -> MutexGuard<'_, Vec<Player>> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Player>)) {
        let mut all = self.all();
        let before = all.clone();
        change(&mut all);
        TAKES_KEYS.store(!all.is_empty(), Ordering::Relaxed);
        if *all != before {
            drop(all);
            self.ctx.request_repaint();
        }
    }

    /// The one that played last.
    pub fn last(&self) -> Option<Player> {
        self.all().last().cloned()
    }

    pub fn any_plays(&self) -> bool {
        self.all().iter().any(|it| it.plays)
    }

    /// Call a method of the one that played last. Returns whether there is one.
    pub fn control(&self, method: &str) -> bool {
        let Some(player) = self.last() else {
            return false;
        };
        let call = [&player.app, PATH, PLAYER, method];
        self.connection.call(call, Args::default(), |_| {});
        true
    }

    pub fn changed(self: &Arc<Self>, signal: &Message) {
        let mut names = signal.args.iter().filter_map(Value::text);
        let app = match &*signal.member {
            "NameOwnerChanged" => {
                let (gone, new) = (names.nth(1), names.next());
                self.change(|all| all.retain(|it| Some(&*it.app) != gone));
                new.unwrap_or_default().to_string()
            }
            "PropertiesChanged" if signal.path == PATH => signal.sender.clone(),
            _ => return,
        };
        if app.is_empty() {
            return;
        }
        let (players, call) = (self.clone(), [&*app, PATH, PROPERTIES, "GetAll"]);
        let args = Args::default().text(PLAYER);
        self.connection.call(call, args, {
            let app = app.clone();
            move |reply| {
                let reply = reply.unwrap_or_default();
                if let Some(player) = reply.first().and_then(|it| read(app, it)) {
                    players.learn(player);
                }
            }
        });
    }

    fn learn(&self, player: Player) {
        self.change(|all| {
            let old = all.iter().position(|it| it.app == player.app);
            let played = old.is_some_and(|it| all.remove(it).plays);
            let at = match player.plays && !played {
                true => all.len(),
                false => old.unwrap_or(0),
            };
            all.insert(at, player);
        });
    }
}

fn read(app: String, about: &Value) -> Option<Player> {
    let song = get(about, "Metadata")?;
    let text = |name| get(song, name).and_then(Value::text).unwrap_or_default();
    let artists = get(song, "xesam:artist").map_or(&[][..], Value::list);
    let artists: Vec<_> = artists.iter().filter_map(Value::text).collect();
    let picture = path(text("mpris:artUrl"));
    let can = |name| get(about, name).and_then(Value::number) == Some(1);
    Some(Player {
        app,
        plays: get(about, "PlaybackStatus")?.text() == Some("Playing"),
        title: text("xesam:title").into(),
        artist: artists.join(", "),
        picture: picture.map(|it| it.to_string_lossy().into_owned()),
        has_previous: can("CanGoPrevious"),
        has_next: can("CanGoNext"),
    })
}
