//! Extensions that others made: a list on the internet, and an archive for each of them.

use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    path::{Component, PathBuf},
    sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use egui::Context;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tar::Archive;
use xz2::read::XzDecoder;

use super::extension::{Extension, ABOUT, FOLDER};
use crate::android::{desktop::apps::files::Linux, proot::account::owner_record};

/// Where `index.json` and the archives are.
const ADDRESS: &str = "https://localdesktop.github.io/extensions";
/// In the user's home.
const LIST: &str = ".cache/localdesktop/extensions.json";
const MAX_LIST: u64 = 16 << 20;
/// How old the list may be, and how long to wait after a try.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const HOUR: Duration = Duration::from_secs(60 * 60);
/// Next to the folder of all extensions, so that none of them can change these: the versions of
/// those from here, and one that isn't complete.
const INSTALLED: &str = "installed.json";
const NEW: &str = "new";

/// Something to install.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Offer {
    pub id: String,
    pub name: String,
    pub about: String,
    pub words: String,
    pub author: String,
    pub license: String,
    pub source: String,
    pub version: String,
    /// `data`, or else it has a program.
    kind: String,
    /// Of the archive, in bytes.
    pub size: u64,
    sha256: String,
    /// Packages of Arch Linux.
    pub needs: Vec<String>,
}

pub const GETTING: &str = "Getting";
/// What it takes to trust a program.
pub const PROGRAM: &str =
    "It runs a program, which can read your files and use the network, like any app you install.";
pub const DATA: &str = "Only data";

enum State {
    Getting,
    Failed(&'static str),
}

#[derive(Default)]
struct Store {
    offers: Arc<Vec<Offer>>,
    /// When it looked for new ones last.
    tried: Option<Instant>,
    /// Of what is being installed, by id.
    states: BTreeMap<String, State>,
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Mutex::default);

fn store() -> MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Offer {
    pub fn is_program(&self) -> bool {
        self.kind != "data"
    }

    /// What to read before getting it.
    pub fn facts(&self) -> [String; 4] {
        let needs = match &self.needs[..] {
            [] => String::new(),
            needs => format!("Needs {}", needs.join(", ")),
        };
        let trust = if self.is_program() { PROGRAM } else { DATA };
        let by = by(&self.author, &self.license);
        [self.about.clone(), by, needs, trust.into()]
    }

    /// How far it is, if somebody wants it.
    pub fn state(&self) -> Option<&'static str> {
        store().states.get(&self.id).map(|it| match it {
            State::Getting => GETTING,
            State::Failed(error) => error,
        })
    }
}

pub fn by(author: &str, license: &str) -> String {
    let parts = [author, license].into_iter().filter(|it| !it.is_empty());
    parts.collect::<Vec<_>>().join(", ")
}

pub fn offers() -> Arc<Vec<Offer>> {
    store().offers.clone()
}

fn read(list: &[u8]) -> io::Result<Arc<Vec<Offer>>> {
    let mut offers: Vec<Offer> = serde_json::from_slice(list)?;
    // It becomes the name of a folder.
    let is_name = |it: char| it.is_ascii_alphanumeric() || it == '-';
    offers.retain(|it| !it.id.is_empty() && it.id.chars().all(is_name));
    Ok(offers.into())
}

/// Read the list, and get a new one if it is old.
pub fn refresh(ctx: &Context) {
    let tried = &mut store().tried;
    if tried.is_some_and(|it| it.elapsed() < HOUR) {
        return;
    }
    *tried = Some(Instant::now());
    let ctx = ctx.clone();
    thread::spawn(move || -> Option<()> {
        let linux = Linux::new()?;
        let list = linux.content(&linux.home.join(LIST));
        if let Ok(offers) = fs::read(&list).and_then(|it| read(&it)) {
            store().offers = offers;
        }
        let changed = fs::metadata(&list).and_then(|it| it.modified()).ok();
        let age = changed.and_then(|it| it.elapsed().ok());
        if age.is_some_and(|it| it < DAY) {
            return None;
        }
        let new = download("index.json", MAX_LIST).ok()?;
        let save = || -> io::Result<()> {
            store().offers = read(&new)?;
            linux.create_folders(&list.with_file_name(""))?;
            fs::write(&list, &new)?;
            linux.own(&list, 0o644)
        };
        if let Err(error) = save() {
            log::warn!("Failed to read the list of extensions: {error}");
        }
        ctx.request_repaint();
        None
    });
}

fn download(name: &str, most: u64) -> Result<Vec<u8>, &'static str> {
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(HOUR);
    let get = || client.build()?.get(format!("{ADDRESS}/{name}")).send();
    let answer = get().and_then(|it| it.error_for_status());
    let answer = answer.map_err(|error| {
        log::warn!("Failed to download {name}: {error}");
        match error.is_status() {
            true => "The store doesn't have it",
            false => "No network",
        }
    })?;
    let mut data = Vec::new();
    let read = answer.take(most).read_to_end(&mut data);
    read.map(|_| data).map_err(|_| "The download stopped")
}

/// Get it, or its new version. The folder of all extensions changes once it is there.
pub fn install(offer: &Offer, ctx: &Context) {
    let old = store().states.insert(offer.id.clone(), State::Getting);
    if matches!(old, Some(State::Getting)) {
        return;
    }
    let (offer, ctx) = (offer.clone(), ctx.clone());
    thread::spawn(move || {
        let name = format!("{}-{}.tar.xz", offer.id, offer.version);
        let result = download(&name, offer.size).and_then(|archive| {
            let hash: String = Sha256::digest(&archive)
                .iter()
                .map(|it| format!("{it:02x}"))
                .collect();
            if !hash.eq_ignore_ascii_case(&offer.sha256) {
                return Err("The download is damaged");
            }
            unpack(&archive, &offer).map_err(|error| {
                log::warn!("Failed to unpack {name}: {error}");
                "The download can't be used"
            })
        });
        match result {
            Ok(()) => store().states.remove(&offer.id),
            Err(error) => store().states.insert(offer.id, State::Failed(error)),
        };
        ctx.request_repaint();
    });
}

/// One after the other.
static CHANGES: Mutex<()> = Mutex::new(());

fn unpack(archive: &[u8], offer: &Offer) -> io::Result<()> {
    let _changes = CHANGES.lock();
    let linux = Linux::new().ok_or(io::ErrorKind::NotFound)?;
    let all = linux.content(&linux.home.join(FOLDER));
    linux.create_folders(&all)?;
    let new = all.with_file_name(NEW);
    let _ = fs::remove_dir_all(&new);
    linux.create_folder(&new, 0o755)?;
    for entry in Archive::new(XzDecoder::new(archive)).entries()? {
        let mut entry = entry?;
        let (kind, path) = (entry.header().entry_type(), entry.path()?.into_owned());
        // Without links and such paths nothing leads out of the folder. PRoot has the owners in
        // hidden files.
        let is_name = |it| match it {
            Component::Normal(name) => !name.as_encoded_bytes().starts_with(b"."),
            _ => it == Component::CurDir,
        };
        let is_fine = (kind.is_file() || kind.is_dir()) && path.components().all(is_name);
        if !is_fine || !entry.unpack_in(&new)? {
            let problem = format!("{} isn't allowed", path.display());
            return Err(io::Error::other(problem));
        }
        linux.own(&new.join(path), entry.header().mode()? & 0o755)?;
    }
    let about: Extension = serde_json::from_slice(&fs::read(new.join(ABOUT))?)?;
    if about.is_program() && !offer.is_program() {
        return Err(io::Error::other(
            "It has a program, which the store didn't say",
        ));
    }
    // They are read again when the folder changes.
    change_installed(&linux, |it| {
        it.insert(offer.id.clone(), offer.version.clone())
    });
    let place = all.join(&offer.id);
    match fs::remove_dir_all(&place) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => fs::rename(&new, &place)?,
    }
    let _ = fs::remove_file(owner_record(&new));
    linux.own(&place, 0o755)
}

/// One that is from here, and can be installed again.
pub fn remove(id: &str, ctx: &Context) {
    let (id, ctx) = (id.to_string(), ctx.clone());
    thread::spawn(move || -> Option<()> {
        let _changes = CHANGES.lock();
        let linux = Linux::new()?;
        let place = linux.content(&linux.home.join(FOLDER)).join(&id);
        if let Err(error) = fs::remove_dir_all(&place) {
            log::warn!("Failed to remove the extension {id}: {error}");
        }
        let _ = fs::remove_file(owner_record(&place));
        change_installed(&linux, |it| it.remove(&id));
        ctx.request_repaint();
        None
    });
}

type Versions = BTreeMap<String, String>;

/// The versions of those from here, by id.
pub fn installed(linux: &Linux) -> Versions {
    let read = fs::read(record(linux)).ok();
    let read = read.and_then(|it| serde_json::from_slice(&it).ok());
    read.unwrap_or_default()
}

fn record(linux: &Linux) -> PathBuf {
    let folder = linux.content(&linux.home.join(FOLDER));
    folder.with_file_name(INSTALLED)
}

fn change_installed<T>(linux: &Linux, change: impl FnOnce(&mut Versions) -> T) {
    let mut all = installed(linux);
    change(&mut all);
    let write = || fs::write(record(linux), serde_json::to_vec_pretty(&all)?);
    if let Err(error) = write() {
        log::warn!("Failed to write which extensions are installed: {error}");
    }
}
