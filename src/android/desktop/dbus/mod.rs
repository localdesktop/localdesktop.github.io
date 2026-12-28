//! What Linux apps ask of the desktop over D-Bus: to show notifications and to open our apps, and
//! the menus they have for it.

pub mod menus;
pub mod players;
pub mod portal;
pub mod tray;
mod wire;

use std::{
    fs,
    io::{Error, Read, Result},
    path::PathBuf,
    sync::{
        mpsc::{channel, Receiver, Sender},
        Arc,
    },
    thread,
    time::Duration,
};

use egui::{Color32, ColorImage, Context, TextureFilter, TextureHandle, TextureOptions};

use self::{
    menus::{Menus, Remote, Source},
    players::Players,
    portal::{Ask, Portal},
    tray::Tray,
    wire::{Args, Connection, Field, Kind, Message, Value},
};
use super::{
    agents::connect,
    apps::OurApp,
    menus::{Item, Menu},
    pictures::{host_path, OURSELVES},
};
use crate::{
    android::proot::{account, desktops, setup::write_file},
    core::config::arch_fs_root,
};

const NAMES: [&str; 5] = [
    "org.freedesktop.Notifications",
    "org.freedesktop.FileManager1",
    "io.github.localdesktop",
    // Apps only tell their menus, and hide their own, while someone has this name.
    "com.canonical.AppMenu.Registrar",
    tray::WATCHER,
];

/// Links that Android has better apps for.
const FOR_ANDROID: [&str; 4] = ["mailto", "tel", "geo", "market"];
/// The first of these that is installed opens websites. Without one, Android does.
const BROWSERS: &str = "firefox.desktop;chromium.desktop;google-chrome.desktop";

/// The largest picture of a notification, in pixels.
const LARGEST_PICTURE: usize = 1024;

pub enum Request {
    /// It replaces the one with the same id.
    Notify(Notice),
    /// The notification with this id is no longer needed.
    Withdraw(u32),
    Open(OurApp),
    /// It is for an app of Android.
    Link(String),
    /// The app with this id ended with this code: see `session::start_app`.
    Stopped(String, i64),
    /// An app wants something of the screen.
    Ask(Ask),
    /// It no longer does: see `Ask::has_path`.
    Withdrawn(String),
}

/// A notification.
pub struct Notice {
    pub id: u32,
    pub app: String,
    pub picture: Option<TextureHandle>,
    /// Names or paths of pictures, the best one first.
    pub icons: Vec<String>,
    /// The name of the app's `.desktop` file.
    pub entry: Option<String>,
    pub title: String,
    pub body: String,
    /// Their names and labels.
    pub actions: Vec<(String, String)>,
    pub critical: bool,
    /// It need not be kept once it was shown.
    pub transient: bool,
    /// How long to show it. Without it, until the user reacts.
    pub time: Option<Duration>,
}

/// The session bus of the Linux apps.
pub struct Bus {
    pub requests: Receiver<Request>,
    connection: Arc<Connection>,
    menus: Arc<Menus>,
    pub players: Arc<Players>,
    pub tray: Arc<Tray>,
}

impl Bus {
    pub fn new(ctx: &Context) -> Self {
        install();
        let connection = Arc::new(Connection::default());
        let menus = Arc::new(Menus::new(connection.clone(), ctx.clone()));
        let players = Arc::new(Players::new(connection.clone(), ctx.clone()));
        let tray = Arc::new(Tray::new(connection.clone(), ctx.clone()));
        let (sender, requests) = channel();
        let mut service = Service {
            connection: connection.clone(),
            menus: menus.clone(),
            players: players.clone(),
            tray: tray.clone(),
            portal: Arc::new(Portal::new(connection.clone())),
            requests: sender,
            ctx: ctx.clone(),
            last_id: 0,
        };
        thread::spawn(move || {
            if desktops::chosen().command.is_some() {
                // Another desktop has its own services.
                return;
            }
            loop {
                // The bus starts after us, and again with every session.
                if let Ok(reader) = service.connection.open(&socket()) {
                    if let Err(error) = service.run(reader) {
                        log::warn!("Lost D-Bus: {error}");
                    }
                }
                thread::sleep(Duration::from_secs(1));
            }
        });
        Self {
            requests,
            connection,
            menus,
            players,
            tray,
        }
    }

    /// What this window's app has told of its menus so far. The first time it is asked for them.
    pub fn menus(&self, source: &Source) -> Vec<Menu> {
        self.menus.of(source)
    }

    pub fn open_menu(&self, source: &Source, menu: Option<&Remote>, items: &[Item]) {
        self.menus.open(source, menu, items);
    }

    pub fn is_awaited(&self, source: &Source) -> bool {
        self.menus.is_awaited(source)
    }

    pub fn choose(&self, source: &Source, command: &Remote) {
        self.menus.choose(source, command);
    }

    fn signal(&self, member: &str, args: Args) {
        let fields = [
            (Field::Path, "/org/freedesktop/Notifications"),
            (Field::Interface, "org.freedesktop.Notifications"),
            (Field::Member, member),
        ];
        self.connection.send(Kind::Signal, &fields, None, args);
    }

    /// The user chose an action of a notification.
    pub fn act(&self, id: u32, action: &str) {
        // It lets the app raise its window. Our compositor takes any token.
        let token = Args::default().number(id).text("localdesktop");
        self.signal("ActivationToken", token);
        self.signal("ActionInvoked", Args::default().number(id).text(action));
    }

    pub fn closed(&self, id: u32, reason: Reason) {
        let args = Args::default().number(id).number(reason as u32);
        self.signal("NotificationClosed", args);
    }
}

fn socket() -> String {
    let uid = account::current().map_or(0, |it| it.uid);
    format!("{}/run/user/{uid}/bus", arch_fs_root())
}

/// Show a notification of our own on any desktop, in place of the one with that number unless it's
/// 0. Returns the number of the new one.
pub fn notify(title: &str, replaces: u32) -> Result<u32> {
    let connection = Connection::default();
    let mut reader = connection.open(&socket())?;
    reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(10)))?;
    let name = NAMES[0];
    let args = Args::default().text(OURSELVES).number(replaces).text("");
    let args = args.text(title).text("").texts(&[]).no_options().signed(-1);
    let (sender, answer) = channel();
    let call = [name, "/org/freedesktop/Notifications", name, "Notify"];
    connection.call(call, args, move |reply| {
        let _ = sender.send(reply.and_then(|it| it.first()?.number()));
    });
    loop {
        connection.take(wire::read(&mut reader)?);
        if let Ok(number) = answer.try_recv() {
            let number = number.ok_or_else(|| Error::other("nobody shows notifications"))?;
            return Ok(number as u32);
        }
    }
}

/// Why a notification is gone.
#[derive(Clone, Copy)]
pub enum Reason {
    Expired = 1,
    Dismissed,
    Withdrawn,
}

struct Service {
    connection: Arc<Connection>,
    menus: Arc<Menus>,
    players: Arc<Players>,
    tray: Arc<Tray>,
    portal: Arc<Portal>,
    requests: Sender<Request>,
    ctx: Context,
    last_id: u32,
}

impl Service {
    fn run(&mut self, mut reader: impl Read) -> Result<()> {
        for name in NAMES {
            // 2: instead of the service of another desktop that is installed.
            let args = Args::default().text(name).number(2);
            self.connection.call_bus("RequestName", args);
        }
        // Those of the last bus.
        self.tray.retain(|_| false);
        self.portal = Arc::new(Portal::new(self.connection.clone()));
        let bus = "org.freedesktop.DBus',member='NameOwnerChanged',arg2='";
        let others = [tray::ITEM, portal::SESSION, bus];
        for interface in menus::INTERFACES.iter().chain(&others) {
            let rule = format!("type='signal',interface='{interface}'");
            self.connection
                .call_bus("AddMatch", Args::default().text(&rule));
        }
        self.players.watch();
        self.ctx.request_repaint();
        loop {
            let message = wire::read(&mut reader)?;
            match message.kind {
                Kind::Call if message.path.starts_with(portal::PATH) => {
                    if let Some(request) = self.portal.called(message) {
                        self.ask(request);
                    }
                }
                Kind::Call => {
                    let answer = self.answer(&message);
                    self.connection.answer(&message, answer);
                }
                Kind::Signal => {
                    self.menus.changed(&message);
                    self.players.changed(&message);
                    self.tray.changed(&message);
                    self.portal.changed(&message);
                }
                Kind::Reply | Kind::Error => self.connection.take(message),
            }
        }
    }

    fn ask(&self, request: Request) {
        let _ = self.requests.send(request);
        self.ctx.request_repaint();
    }

    fn answer(&mut self, call: &Message) -> std::result::Result<Args, &'static str> {
        let mut answer = Args::default();
        let first = call.args.first();
        match call.member.as_str() {
            "Notify" => {
                let notice = self.notice(&call.args);
                let notice = notice.ok_or("org.freedesktop.DBus.Error.InvalidArgs")?;
                answer = answer.number(notice.id);
                self.ask(Request::Notify(notice));
            }
            "CloseNotification" => {
                let id = first.and_then(Value::number).unwrap_or_default();
                self.ask(Request::Withdraw(id as u32));
            }
            "GetCapabilities" => {
                answer = answer.texts(&["actions", "body", "icon-static", "persistence"]);
            }
            "GetServerInformation" => {
                answer = answer.text(OURSELVES).text(OURSELVES);
                answer = answer.text(env!("CARGO_PKG_VERSION")).text("1.2");
            }
            "ShowFolders" | "ShowItems" | "ShowItemProperties" => {
                let paths = first.map_or(&[][..], Value::list).iter();
                let mut paths: Vec<_> = paths.filter_map(|it| path(it.text()?)).collect();
                if call.member != "ShowFolders" {
                    // A folder opens once, with its first file selected.
                    paths.dedup_by(|a, b| a.parent() == b.parent());
                    for path in &mut paths {
                        if host_path(&path.to_string_lossy()).is_dir() {
                            path.pop();
                        }
                    }
                }
                for path in paths {
                    self.ask(Request::Open(OurApp::Files(Some(path))));
                }
            }
            "Files" => {
                let folder = first.and_then(Value::text).and_then(path);
                self.ask(Request::Open(OurApp::Files(folder)));
            }
            "Terminal" => {
                let command = first.and_then(Value::text).filter(|it| !it.is_empty());
                self.ask(Request::Open(OurApp::Terminal(command.map(Into::into))));
            }
            "Settings" => self.ask(Request::Open(OurApp::Settings)),
            "Android" => {
                let link = first.and_then(Value::text).unwrap_or_default();
                let mut known = FOR_ANDROID.iter().chain(&["http", "https"]);
                if known.any(|it| link.split(':').next() == Some(it)) {
                    self.ask(Request::Link(link.into()));
                }
            }
            "Stopped" => {
                if let [Value::Text(app), Value::Number(code)] = &call.args[..] {
                    self.ask(Request::Stopped(app.clone(), *code));
                }
            }
            // One that uses the desktop: see `localdesktop-mcp`.
            "Agent" => {
                let process = first.and_then(Value::number).unwrap_or_default();
                let folder = connect(process as i32);
                answer = answer.text(&folder.map_err(|_| "org.freedesktop.DBus.Error.IOError")?);
            }
            "Ping" => {}
            "RegisterStatusNotifierItem" => {
                let at = first.and_then(Value::text).unwrap_or_default();
                self.tray.add(&call.sender, at);
            }
            "Introspect" if call.path == "/StatusNotifierWatcher" => {
                answer = answer.text(tray::DESCRIPTION);
            }
            "Get" => match call.args.get(1).and_then(Value::text) {
                Some("IsStatusNotifierHostRegistered") => {
                    answer = answer.variant(b'b', &Value::Number(1));
                }
                Some("ProtocolVersion") => answer = answer.variant(b'i', &Value::Number(0)),
                _ => return Err("org.freedesktop.DBus.Error.UnknownProperty"),
            },
            _ => return Err("org.freedesktop.DBus.Error.UnknownMethod"),
        }
        Ok(answer)
    }

    /// From the arguments of `Notify`.
    fn notice(&mut self, args: &[Value]) -> Option<Notice> {
        let [app, replaces, icon, title, body, actions, hints, time] = args else {
            return None;
        };
        let hint = |name: &str| menus::get(hints, name);
        let id = match replaces.number()? {
            0 => {
                self.last_id += 1;
                self.last_id
            }
            id => id as u32,
        };
        let picture = ["image-data", "image_data", "icon_data"];
        let picture = picture.iter().find_map(|name| picture_from(hint(name)?));
        let icons = [hint("image-path"), hint("image_path"), Some(icon)];
        let icons = icons.into_iter().flatten().filter_map(Value::text);
        let icons = icons.filter(|it| !it.is_empty()).map(|icon| {
            let path = path(icon).map(|it| it.to_string_lossy().into_owned());
            path.unwrap_or(icon.into())
        });
        let critical = hint("urgency").and_then(Value::number) == Some(2);
        let actions = actions.list().chunks_exact(2);
        Some(Notice {
            id,
            app: app.text()?.into(),
            picture: picture.map(|image| {
                let options = TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));
                self.ctx.load_texture("notification", image, options)
            }),
            icons: icons.collect(),
            entry: hint("desktop-entry").and_then(Value::text).map(Into::into),
            title: plain(title.text()?),
            body: plain(body.text()?),
            actions: actions
                .filter_map(|it| Some((it[0].text()?.into(), it[1].text()?.into())))
                .collect(),
            critical,
            transient: hint("transient").and_then(Value::number) == Some(1),
            time: match time.number()? {
                0 => None,
                _ if critical => None,
                time if time > 0 => Some(Duration::from_millis(time as u64)),
                _ => Some(Duration::from_secs(5)),
            },
        })
    }
}

/// From a `file:` address, or from a path as people write it in a shell.
pub fn path(address: &str) -> Option<PathBuf> {
    if address.starts_with('/') {
        return Some(address.into());
    }
    reqwest::Url::parse(address).ok()?.to_file_path().ok()
}

/// From a hint of the type `(iiibiiay)`.
fn picture_from(hint: &Value) -> Option<ColorImage> {
    let [width, height, row, _, bits, channels, Value::Bytes(bytes)] = hint.list() else {
        return None;
    };
    let size = |value: &Value| value.number()?.try_into().ok();
    let (width, height, row): (usize, usize, usize) = (size(width)?, size(height)?, size(row)?);
    let channels: usize = size(channels)?;
    let fits = (1..=LARGEST_PICTURE).contains(&width) && (1..=LARGEST_PICTURE).contains(&height);
    if !fits || bits.number()? != 8 || !matches!(channels, 3 | 4) {
        return None;
    }
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        let line = bytes.get(y * row..y * row + width * channels)?;
        pixels.extend(line.chunks_exact(channels).map(|it| match *it {
            [r, g, b, a] => Color32::from_rgba_unmultiplied(r, g, b, a),
            _ => Color32::from_rgb(it[0], it[1], it[2]),
        }));
    }
    Some(ColorImage::new([width, height], pixels))
}

/// Apps may send a little HTML, even though we don't ask for it.
fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text.trim();
    while let Some(start) = rest.find('<') {
        let tag = &rest[start + 1..];
        let end = tag.find('>').map_or(0, |end| end + 1);
        let name = tag[..end].trim_start_matches('/');
        let name = name.split([' ', '/', '>']).next().unwrap_or_default();
        if ["b", "i", "u", "a", "img"].contains(&name) {
            plain += &rest[..start];
            rest = &tag[end..];
        } else {
            plain += &rest[..=start];
            rest = tag;
        }
    }
    plain += rest;
    for (code, letter) in [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&apos;", "'"),
        ("&#39;", "'"),
        ("&amp;", "&"),
    ] {
        plain = plain.replace(code, letter);
    }
    plain
}

/// Tell Linux about us, before the bus starts.
fn install() {
    portal::install();
    // The bus knows nobody with the user id Android gave us. Only this app gets to its socket.
    write_file(
        "etc/dbus-1/session.d/localdesktop.conf",
        r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <auth>ANONYMOUS</auth>
  <allow_anonymous/>
</busconfig>
"#,
        0o644,
    );
    let entry = |id: &str, name: &str, icon: &str, more: &str| {
        write_file(
            &format!("usr/local/share/applications/{id}.desktop"),
            format!(
                "[Desktop Entry]
Type=Application
Name={name}
Icon={icon}
Exec=gdbus call --session --dest io.github.localdesktop --object-path / --method io.github.localdesktop.{name}{more}
# The desktop lists its own apps itself.
NoDisplay=true
"
            ),
            0o644,
        );
    };
    let folders = " %u\nMimeType=inode/directory;";
    entry("files", "Files", "system-file-manager", folders);
    entry("terminal", "Terminal", "utilities-terminal", "");
    entry("settings", "Settings", "preferences-system", "");
    let types = FOR_ANDROID.map(|it| format!("x-scheme-handler/{it}"));
    let links = format!(" %u\nMimeType={};", types.join(";"));
    if desktops::chosen().command.is_none() {
        entry("android", "Android", "phone", &links);
    } else {
        let _ = fs::remove_file(host_path("/usr/local/share/applications/android.desktop"));
    }
    let links = types.map(|it| format!("{it}=android.desktop\n")).concat();
    // The defaults of this desktop alone, below the user's own.
    write_file(
        "etc/xdg/localdesktop-mimeapps.list",
        format!(
            "[Default Applications]
{links}inode/directory=files.desktop
x-scheme-handler/http={BROWSERS};android.desktop
x-scheme-handler/https={BROWSERS};android.desktop
text/html={BROWSERS}
text/plain=org.kde.kate.desktop
application/json=org.kde.kate.desktop
application/xml=org.kde.kate.desktop
application/pdf=okularApplication_pdf.desktop
image/gif=org.kde.gwenview.desktop
image/jpeg=org.kde.gwenview.desktop
image/png=org.kde.gwenview.desktop
image/svg+xml=org.kde.gwenview.desktop
image/webp=org.kde.gwenview.desktop
"
        ),
        0o644,
    );
    // GLib and others start this for apps that need a terminal.
    write_file(
        "usr/local/bin/xdg-terminal-exec",
        r#"#!/bin/bash
[ $# = 0 ] || command="cd $(printf %q "$PWD"); $(printf '%q ' "$@")"
exec dbus-send --session --print-reply=literal --dest=io.github.localdesktop / io.github.localdesktop.Terminal string:"$command"
"#,
        0o755,
    );
    // What agents start to use the desktop. It ends with them. Some pass on no address of the bus.
    write_file(
        "usr/local/bin/localdesktop-mcp",
        r#"#!/bin/sh
export DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$(id -u)/bus"
dir=$(dbus-send --session --print-reply=literal --dest=io.github.localdesktop / io.github.localdesktop.Agent uint32:$$ | tr -d ' ')
[ -p "$dir/in" ] || { echo "Local Desktop's own desktop isn't running." >&2; exit 1; }
exec 3>"$dir/in"
cat "$dir/out" 3>&- &
exec cat >&3 3>&-
"#,
        0o755,
    );
}
