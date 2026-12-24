//! The icons that programs show in the bar: `org.kde.StatusNotifierItem`, which most toolkits
//! speak. We are both the watcher that they register with and the host that shows them.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
};

use egui::{Color32, ColorImage, Context, Id, Popup, TextureHandle, TextureOptions};

use super::{
    menus::{get, Source},
    wire::{Args, Connection, Message, Value},
};
use crate::android::desktop::{pictures, shell::theme};

pub const WATCHER: &str = "org.kde.StatusNotifierWatcher";
pub const ITEM: &str = "org.kde.StatusNotifierItem";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// Qt only uses what it finds in this.
pub const DESCRIPTION: &str = r#"<node><interface name="org.kde.StatusNotifierWatcher">
<method name="RegisterStatusNotifierItem"><arg type="s" direction="in"/></method>
<property name="IsStatusNotifierHostRegistered" type="b" access="read"/>
<property name="ProtocolVersion" type="i" access="read"/>
</interface></node>"#;

/// Of an icon, in points.
pub const SIZE: f32 = 20.0;
/// Without a color, and darker than this, it can't be seen on the bar.
const DARK: u8 = 140;

pub struct Item {
    /// Its program on the bus, and where it has the icon.
    program: String,
    path: String,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    look: Option<Look>,
    asked: bool,
    /// It changed since we asked.
    stale: bool,
}

/// What a program told about its icon.
#[derive(Clone)]
pub struct Look {
    pub title: String,
    pub picture: Option<TextureHandle>,
    pub menu: Option<Source>,
    /// A click opens the menu, too.
    pub is_menu: bool,
}

impl Item {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn id(&self) -> (&str, &str) {
        (&self.program, &self.path)
    }

    /// None while it wants to be hidden.
    pub fn look(&self) -> Option<Look> {
        self.state().look.clone()
    }
}

pub struct Tray {
    connection: Arc<Connection>,
    ctx: Context,
    items: Mutex<Vec<Arc<Item>>>,
}

impl Tray {
    pub fn new(connection: Arc<Connection>, ctx: Context) -> Self {
        Self {
            connection,
            ctx,
            items: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Arc<Item>>> {
        self.items.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn items(&self) -> Vec<Arc<Item>> {
        self.lock().clone()
    }

    /// Keep those that this is true for.
    pub fn retain(&self, keep: impl Fn(&Item) -> bool) {
        let mut items = self.lock();
        let before = items.len();
        items.retain(|it| keep(it));
        if items.len() < before {
            self.ctx.request_repaint();
        }
    }

    /// `at`: a path, or another name of the program.
    pub fn add(self: &Arc<Self>, program: &str, at: &str) {
        let path = if at.starts_with('/') {
            at
        } else {
            "/StatusNotifierItem"
        };
        let item = Arc::new(Item {
            program: program.into(),
            path: path.into(),
            state: Mutex::default(),
        });
        let mut items = self.lock();
        items.retain(|it| it.id() != item.id());
        items.push(item.clone());
        drop(items);
        self.ask(&item);
    }

    pub fn changed(self: &Arc<Self>, signal: &Message) {
        if signal.member == "NameOwnerChanged" {
            // Of a program that is gone, or a player, which has no item under that name.
            let name = signal.args.first().and_then(Value::text);
            self.retain(|it| Some(&*it.program) != name);
        }
        for item in self.items() {
            // Nobody sees its hint.
            if item.id() == (&signal.sender, &signal.path) && signal.member != "NewToolTip" {
                self.ask(&item);
            }
        }
    }

    fn ask(self: &Arc<Self>, item: &Arc<Item>) {
        let mut state = item.state();
        state.stale = state.asked;
        if std::mem::replace(&mut state.asked, true) {
            return;
        }
        drop(state);
        let to = [&*item.program, &item.path, PROPERTIES, "GetAll"];
        let args = Args::default().text(ITEM);
        let (tray, item) = (self.clone(), item.clone());
        self.connection.call(to, args, move |answer| {
            // Finding a picture takes a while.
            thread::spawn(move || {
                let look = answer.and_then(|it| tray.look(&item, it.first()?));
                let mut state = item.state();
                state.look = look;
                state.asked = false;
                let stale = state.stale;
                drop(state);
                if stale {
                    tray.ask(&item);
                }
                tray.ctx.request_repaint();
            });
        });
    }

    fn look(&self, item: &Item, properties: &Value) -> Option<Look> {
        let text = |name: &str| {
            let text = get(properties, name).and_then(Value::text);
            text.filter(|it| !it.is_empty())
        };
        let status = text("Status").unwrap_or_default();
        if status == "Passive" {
            return None;
        }
        let kind = match status {
            "NeedsAttention" => ["AttentionIcon", "Icon"],
            _ => ["Icon", "AttentionIcon"],
        };
        let pixels = (SIZE * self.ctx.pixels_per_point()).round() as u32;
        let picture = kind.iter().find_map(|kind| {
            let name = text(&format!("{kind}Name"));
            let named = name.and_then(|name| {
                let folder = text("IconThemePath").unwrap_or_default();
                let path = |end| format!("{folder}/{name}.{end}");
                pictures::find_first(&[name, &path("svg"), &path("png")], pixels)
            });
            named.or_else(|| largest(get(properties, &format!("{kind}Pixmap"))?))
        });
        let options = TextureOptions::LINEAR;
        let picture = picture.map(|it| self.ctx.load_texture("tray", light(it), options));

        let old = item.look();
        let menu = text("Menu").filter(|it| *it != "/NO_DBUSMENU" && *it != "/");
        let menu = menu.map(|path| {
            let old = old.as_ref().and_then(|it| it.menu.clone());
            let old = old.filter(|it| it.path() == path);
            old.unwrap_or_else(|| Source::single(item.program.clone(), path.into()))
        });
        let is_menu = get(properties, "ItemIsMenu").and_then(Value::number) == Some(1);
        Some(Look {
            title: text("Title").or(text("Id")).unwrap_or_default().into(),
            picture,
            menu,
            is_menu,
        })
    }

    /// The user clicked it. Those that can't be are only there for their menu.
    pub fn activate(&self, item: &Item, menu: Id) {
        let ctx = self.ctx.clone();
        let to = [&item.program, &item.path, ITEM, "Activate"];
        let args = Args::default().signed(0).signed(0);
        self.connection.call(to, args, move |answer| {
            if answer.is_none() {
                Popup::open_id(&ctx, menu);
                ctx.request_repaint();
            }
        });
    }
}

/// From pictures of the type `(iiay)`: alpha, red, green and blue.
fn largest(pictures: &Value) -> Option<ColorImage> {
    let pictures = pictures.list().iter().filter_map(|it| match it.list() {
        [width, height, Value::Bytes(bytes)] => {
            let size = [width, height].map(|it| it.number().unwrap_or_default() as usize);
            let fits = size[0].checked_mul(size[1])?.checked_mul(4)? == bytes.len();
            (fits && !bytes.is_empty()).then_some((size, bytes))
        }
        _ => None,
    });
    let (size, bytes) = pictures.max_by_key(|it| it.0[0])?;
    let pixels = bytes.chunks_exact(4);
    let pixels = pixels.map(|it| Color32::from_rgba_unmultiplied(it[1], it[2], it[3], it[0]));
    Some(ColorImage::new(size, pixels.collect()))
}

/// Many are dark, for a light bar.
fn light(mut picture: ColorImage) -> ColorImage {
    let is_dark = picture.pixels().iter().all(|it| {
        let [r, g, b, a] = it.to_srgba_unmultiplied();
        let (least, most) = (r.min(g).min(b), r.max(g).max(b));
        a < 32 || (most - least < 24 && most < DARK)
    });
    if is_dark {
        for pixel in picture.pixels_mut() {
            *pixel = theme::LIGHT.gamma_multiply_u8(pixel.a());
        }
    }
    picture
}
