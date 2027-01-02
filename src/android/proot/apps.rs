//! The apps that the setup and the settings offer, and the queue that installs, removes and updates
//! packages in the background, so that nothing has to wait for them.

use super::{
    account,
    process::arch,
    setup::{
        is_pacman_running, is_unfinished, mend_package_records, missing_packages,
        pacman::{self, Pacman, CLEAN},
        write_file,
    },
};
use crate::{
    android::desktop::{
        dbus,
        session::{self, quote},
    },
    core::config::arch_fs_root,
};
use egui::Context;
use serde::Serialize;
use std::{
    fs,
    path::Path,
    sync::{LazyLock, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

#[derive(Serialize)]
pub struct App {
    /// The name of its package, which is how pacman knows it once it is installed.
    pub id: &'static str,
    pub name: &'static str,
    /// What it is.
    pub about: &'static str,
    /// The megabytes to download, with all it needs that a new installation doesn't have.
    pub download: u32,
    /// Installs it or updates it, with the functions of [`TOOLS`].
    #[serde(skip)]
    install: &'static str,
}

impl App {
    pub fn is_from_aur(&self) -> bool {
        self.install.contains("aur $id")
    }

    /// The repository it comes from, if it is one of ArtCraft.
    pub fn craft(&self) -> Option<&str> {
        self.id.strip_prefix("ai.storyteller.")
    }
}

pub fn all() -> impl Iterator<Item = &'static App> {
    APPS.iter().flat_map(|it| it.1)
}

/// An app from the repositories of Arch Linux ARM.
const fn get(id: &'static str, name: &'static str, about: &'static str, download: u32) -> App {
    App {
        id,
        name,
        about,
        download,
        install: "get $id",
    }
}

const fn aur(id: &'static str, name: &'static str, about: &'static str, download: u32) -> App {
    App {
        install: "aur $id",
        ..get(id, name, about, download)
    }
}

/// One of ArtCraft's, whose packages are only in the releases of its repository.
const fn craft(id: &'static str, name: &'static str, about: &'static str, download: u32) -> App {
    App {
        install: "craft ${id##*.}",
        ..get(id, name, about, download)
    }
}

/// Our packages around what the installer of Nix brings, and around what comes from there.
pub const NIX: &str = "localdesktop-nix";
pub const BLENDER: &str = "localdesktop-blender";

/// In groups. All of them run without a sandbox, FUSE and systemd.
pub const APPS: &[(&str, &[App])] = &[
    (
        "Terminal",
        &[
            App {
                install: "aur $id; get base-devel",
                ..aur("paru-bin", "paru", "AUR", 109)
            },
            App {
                install: concat!(
                    "zshrc() { cat <<'END'\n",
                    include_str!("apps/zshrc"),
                    "END\n}\n",
                    include_str!("apps/zsh.sh"),
                ),
                ..get("localdesktop-zsh", "Zsh", "Shell, Starship prompt", 12)
            },
            get("neovim", "Neovim", "Editor", 9),
            get("tmux", "tmux", "Split screen", 1),
        ],
    ),
    (
        "Internet",
        &[
            get("firefox", "Firefox", "Browser", 74),
            get("chromium", "Chromium", "Browser", 135),
            get("thunderbird", "Thunderbird", "Mail", 80),
            get("signal-desktop", "Signal", "Chat", 106),
            get("syncthing", "Syncthing", "File sync", 10),
            get("filezilla", "FileZilla", "FTP", 16),
        ],
    ),
    (
        "Office",
        &[
            App {
                // With fonts as wide as Calibri and Cambria, so that files from Word keep their
                // pages, and the user's language for its menus and for spelling.
                install: "get $id ttf-carlito ttf-caladea \
                    $(first $id-$language-$country $id-$language) \
                    $(first hunspell-${language}_$country hunspell-$language hunspell-${language}_any \
                    hunspell-$language-classical hunspell-${language}_gb)",
                ..get("libreoffice-fresh", "LibreOffice", "Documents", 191)
            },
            App {
                // It doesn't start without these, which its package doesn't mention.
                install: "get $id kdeclarative qqc2-desktop-style",
                ..get("marknote", "Marknote", "Notes", 7)
            },
            get("xournalpp", "Xournal++", "Handwriting", 4),
            get("pdfarranger", "PDF Arranger", "PDF pages", 12),
            get("keepassxc", "KeePassXC", "Passwords", 14),
        ],
    ),
    (
        "Graphics",
        &[
            get("gimp", "GIMP", "Photos", 61),
            App {
                install: concat!(
                    "install_nix() {\n",
                    include_str!("apps/nix.sh"),
                    "\n}\n",
                    include_str!("apps/blender.sh"),
                ),
                ..get(BLENDER, "Blender", "3D", 990)
            },
            get("krita", "Krita", "Painting", 94),
            get("inkscape", "Inkscape", "Drawings", 78),
            get("freecad", "FreeCAD", "3D", 248),
        ],
    ),
    (
        "Sound and video",
        &[
            get("mpv", "mpv", "Player", 4),
            get("audacity", "Audacity", "Sound editor", 40),
            get("kdenlive", "Kdenlive", "Video editor", 63),
        ],
    ),
    (
        "ArtCraft",
        &[
            craft("ai.storyteller.photocraft", "PhotoCraft", "Photos", 149),
            craft("ai.storyteller.lightcraft", "LightCraft", "Raw photos", 124),
            craft("ai.storyteller.vectorcraft", "VectorCraft", "Drawings", 169),
            craft("ai.storyteller.figcraft", "FigCraft", "Interfaces", 102),
            craft("ai.storyteller.designcraft", "DesignCraft", "Page layout", 122),
            craft("ai.storyteller.filmcraft", "FilmCraft", "Video editor", 93),
            craft("ai.storyteller.effectcraft", "EffectCraft", "Motion graphics", 77),
            craft("ai.storyteller.anicraft", "AniCraft", "Animation", 23),
            craft("ai.storyteller.soundcraft", "SoundCraft", "Music", 19),
            craft("ai.storyteller.texturecraft", "TextureCraft", "3D textures", 51),
            craft("ai.storyteller.materialcraft", "MaterialCraft", "3D materials", 71),
            craft("ai.storyteller.cadcraft", "CADCraft", "CAD", 69),
            craft("ai.storyteller.wordcraft", "WordCraft", "Documents", 120),
            craft("ai.storyteller.gridcraft", "GridCraft", "Spreadsheets", 45),
            craft("ai.storyteller.deckcraft", "DeckCraft", "Slides", 94),
            craft("ai.storyteller.pdfcraft", "PdfCraft", "PDFs", 114),
            craft("ai.storyteller.craft-anything", "Craft Anything", "App builder", 55),
        ],
    ),
    (
        "Development",
        &[
            App {
                install: r#"
latest=https://github.com/rokartur/rscode/releases/latest/download/linux-arm64.json
url=$(curl -fsSL $latest | sed -n 's/.*"url": "\(.*\)\.tar\.gz".*/\1.pacman/p')
echo '==> Downloading'
curl -fsSL -o rscode.pacman "$url"
get git
pacman -U rscode.pacman"#,
                ..get("rscode", "RS Code", "Code editor", 223)
            },
            aur("visual-studio-code-bin", "VS Code", "Code editor", 237),
            get("npm", "Node.js", "JavaScript", 21),
            App {
                install: include_str!("apps/nix.sh"),
                ..get(NIX, "Nix", "Package manager", 26)
            },
            get("uv", "uv", "Python", 12),
            App {
                // Any Java would do, but pacman would take the one for developers.
                install: "get --asdeps jre-openjdk; aur $id",
                ..aur("dbeaver-ce-bin", "DBeaver", "Databases", 166)
            },
            get("yaak", "Yaak", "APIs", 104),
        ],
    ),
    (
        "AI",
        &[
            aur("claude-desktop", "Claude Desktop", "Chat", 179),
            aur("claude-code", "Claude Code", "Terminal", 351),
            App {
                install: r#"
echo '==> Downloading'
curl -fsSL -o install.sh https://persistent.oaistatic.com/codex-app-prod/linux/install-arch.sh
bash install.sh"#,
                ..get("chatgpt-bin", "Codex", "ChatGPT", 570)
            },
            aur("antigravity", "Antigravity", "Google", 226),
            aur("opencode-desktop-bin", "OpenCode", "Open source", 148),
        ],
    ),
];

/// What the commands above build on, as root and with `$user`, `$id`, `$language` and `$country`.
/// Building a package needs no password this way.
const TOOLS: &str = r#"
until curl -fsSIo /dev/null http://mirror.archlinuxarm.org; do
    echo '==> Waiting for the internet'
    sleep 20
done
dir=/var/cache/localdesktop
rm -rf $dir
install -d -o $user $dir
cd $dir
export TMPDIR=$dir

# In two steps, or --asdeps would also count for the apps that are upgraded, and nothing would bring
# the qt6-webengine that `upgrade` leaves out.
get() {
    upgrade
    pacman -S --needed "$@"
}

# The first of these packages that there is.
first() {
    for name; do
        pacman -Si $name > /dev/null 2>&1 && echo $name && break
    done
}

# The packages are only for this device, so packing them well would be a waste of time.
aur() {
    curl -fsSL https://aur.archlinux.org/cgit/aur.git/snapshot/$1.tar.gz |
        runuser -u $user -- tar xz --strip-components=1
    get --asdeps fakeroot $(sed -nE 's/^\s*(make)?depends(_aarch64)? = //p' .SRCINFO)
    printf '. /etc/makepkg.conf\nOPTIONS=(!strip !debug)\nPKGEXT=.pkg.tar\n' > makepkg.conf
    runuser -u $user -- makepkg -d --config makepkg.conf
    pacman -U *.pkg.tar
}

# Makes what is in the folder `files` a package, for something that isn't one: so pacman knows it, and
# can remove it with its own script `.INSTALL`. Takes a name, a version, a description, a file that the user
# may change, and the packages it needs.
pack() {
    name=$1 version=$2 about=$3 config=$4
    shift 4
    {
        printf '%s = %s\n' pkgname $name pkgbase $name pkgver "$version-1" pkgdesc "$about" \
            builddate $(date +%s) size $(du -sb files | cut -f1) arch any
        [ -z "$config" ] || echo "backup = $config"
        for need; do echo "depend = $need"; done
    } > files/.PKGINFO
    tar cf $name.pkg.tar -C files .PKGINFO .INSTALL $(ls files)
    pacman -U $name.pkg.tar
    rm -rf files
}

craft() {
    from=https://github.com/storytold/$1/releases
    tag=$(curl -fsSo /dev/null -w '%{redirect_url}' $from/latest)
    tag=${tag##*/}
    echo '==> Downloading'
    curl -fsSLO $from/download/$tag/$1-${tag##*v}-linux-aarch64.pkg.tar.zst
    upgrade
    pacman -U *.pkg.tar.zst
}
"#;

/// If Android ended us right after it, there is nothing left to remove.
const REMOVE: &str = "if pacman -Qq $id > /dev/null 2>&1; then pacman -Rsc $id; fi";

/// By the name of a package.
#[derive(Clone, PartialEq)]
pub enum Job {
    Install(String),
    Remove(String),
    /// Everything that is in the repositories.
    Update,
}

impl Job {
    /// The same as a line of the file.
    fn line(&self) -> String {
        match self {
            Self::Install(id) => id.clone(),
            Self::Remove(id) => format!("-{id}"),
            Self::Update => "*".into(),
        }
    }

    fn read(line: &str) -> Self {
        match line.strip_prefix('-') {
            Some(id) => Self::Remove(id.into()),
            None if line == "*" => Self::Update,
            None => Self::Install(
                // What version 4.1 called them.
                match line {
                    "paru" => "paru-bin",
                    "claude" => "claude-desktop",
                    "codex" => "chatgpt-bin",
                    "opencode" => "opencode-desktop-bin",
                    id => id,
                }
                .into(),
            ),
        }
    }
}

/// What there is to do, the first of it right now.
#[derive(Clone, Default)]
pub struct Queue {
    pub jobs: Vec<Job>,
    /// What the first one does, and how much of that is done.
    pub status: String,
    pub part: f32,
    can_stop: bool,
    stopped: bool,
    /// Those that weren't stopped, and why one didn't work.
    pub ended: Vec<(Job, Result<(), String>)>,
    /// `$language` and `$country`, for the script.
    locale: String,
    /// What shows this, if it does.
    shown: Option<Context>,
}

/// With what is left from the last time.
static QUEUE: LazyLock<Mutex<Queue>> = LazyLock::new(|| {
    let lines = fs::read_to_string(Path::new(arch_fs_root()).join(FILE)).unwrap_or_default();
    let jobs = lines.lines().map(Job::read).collect();
    Mutex::new(Queue {
        jobs,
        ..Default::default()
    })
});

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Queue {
    /// As it is now. The next change draws `ctx` again.
    pub fn show(ctx: &Context) -> Self {
        let mut queue = queue();
        queue.shown = Some(ctx.clone());
        queue.clone()
    }

    /// All that wait can be, and the first one unless it changes packages right now.
    pub fn can_stop(&self, job: &Job) -> bool {
        self.jobs.first() != Some(job) || self.can_stop && !self.stopped
    }

    /// Why it didn't work the last time.
    pub fn failure(&self, job: &Job) -> Option<&String> {
        let mut last = self.ended.iter().rev();
        last.find(|it| it.0 == *job)?.1.as_ref().err()
    }

    fn changed(&mut self) {
        if let Some(ctx) = self.shown.take() {
            ctx.request_repaint();
        }
    }

    fn save(&mut self) {
        let lines: Vec<_> = self.jobs.iter().map(Job::line).collect();
        pick(&lines);
        self.changed();
    }

    fn tell(&mut self, status: &str, part: f64, can_stop: bool) {
        let part = part as f32;
        if (&*self.status, self.part, self.can_stop) != (status, part, can_stop) {
            (self.status, self.part, self.can_stop) = (status.into(), part, can_stop);
            self.changed();
        }
    }
}

/// The jobs that are left, one per line: the next start goes on with them.
const FILE: &str = "etc/localdesktop/apps";

pub fn pick(ids: &[String]) {
    write_file(FILE, ids.join("\n"), 0o644);
}

/// Install apps in this language from now on: see `Language::words`.
pub fn speak(language: &str) {
    let name = language.to_lowercase();
    let name = name.split('@').next().unwrap_or_default();
    let (language, country) = name.split_once('_').unwrap_or((name, ""));
    queue().locale = format!("language={language} country={country}");
}

/// Do what is left from the last time.
pub fn start() {
    let mut queue = queue();
    let is_behind = queue.jobs.is_empty() && is_unfinished() || !missing_packages().is_empty();
    if is_behind && !queue.jobs.contains(&Job::Update) {
        queue.jobs.push(Job::Update);
    }
    drop(queue);
    work();
}

pub fn add(job: Job) {
    let mut queue = queue();
    if !queue.jobs.contains(&job) {
        queue.jobs.push(job);
        queue.save();
        thread::spawn(work);
    }
}

/// Whether it is still to be done.
pub fn is_left(job: &Job) -> bool {
    queue().jobs.contains(job)
}

pub fn stop(job: &Job) {
    let mut queue = queue();
    if queue.jobs.first() != Some(job) {
        queue.jobs.retain(|it| it != job);
        queue.save();
    } else if queue.can_stop {
        queue.stopped = true;
        queue.changed();
    }
}

/// Until nothing is left.
fn work() {
    static WORKING: Mutex<()> = Mutex::new(());
    let _working = WORKING.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        let Some(job) = queue().jobs.first().cloned() else {
            return;
        };
        let result = run(&job);
        let mut queue = queue();
        queue.jobs.remove(0);
        // It may have been done before it could stop.
        if !std::mem::take(&mut queue.stopped) || result.is_ok() {
            queue.ended.push((job, result));
        }
        queue.tell("", 0.0, false);
        queue.save();
    }
}

fn run(job: &Job) -> Result<(), String> {
    let account = account::current().ok_or("There is no user")?;
    let app = |id: &str| all().find(|it| it.id == id);
    let name = |id| app(id).map_or(id, |it| it.name);
    let install = |id| app(id).map_or("get $id", |it| it.install);
    let (id, what, commands) = match job {
        Job::Install(id) => (&**id, name(id), format!("{TOOLS}\n{}", install(id))),
        Job::Remove(id) => (&**id, name(id), REMOVE.into()),
        Job::Update => {
            let missing = missing_packages().join(" ");
            ("", "updates", format!("{TOOLS}\nupgrade {missing}"))
        }
    };
    let is_removal = matches!(job, Job::Remove(_));
    let (user, id, locale) = (account.name, quote(id), queue().locale.clone());
    let script = format!("user={user} id={id} {locale}\n{commands}");
    queue().tell("Preparing", 0.0, true);
    let notice = match is_removal {
        true => 0,
        false => notify(&format!("Installing {what}"), 0),
    };
    let report = |pacman: &Pacman| {
        let mut queue = queue();
        let status = match is_removal {
            true => "Removing".into(),
            false => pacman.detail(),
        };
        queue.tell(&status, pacman.fraction(), pacman.can_stop());
        if queue.stopped && queue.can_stop {
            pacman.stop();
        }
    };
    let mut result = Err(String::new());
    // Twice, because the connection may only be gone for a moment.
    for _ in 0..2 {
        while is_pacman_running() && !queue().stopped {
            queue().tell("Waiting for pacman in the Terminal", 0.0, true);
            thread::sleep(Duration::from_secs(2));
        }
        if queue().stopped {
            break;
        }
        result = pacman::run(&script, true, |line| log::info!("{line}"), report);
        if result.is_ok() {
            break;
        }
    }
    if result.is_err() {
        mend_package_records();
        let _ = arch(CLEAN, None).status();
    }
    let text = match (&result, queue().stopped) {
        (Ok(()), _) | (_, true) if is_removal => return result,
        (Ok(()), _) if *job == Job::Update => "Updates are installed".into(),
        (Ok(()), _) => format!("{what} is ready"),
        (_, true) => format!("Stopped installing {what}"),
        _ if is_removal => format!("Couldn't remove {what}"),
        _ => format!("Couldn't install {what}"),
    };
    log::info!("{text}");
    if result.is_ok() && [NIX, BLENDER].map(quote).contains(&id) {
        session::read_profile();
    }
    notify(&text, notice);
    result
}

/// The desktop may still be starting. One without notifications only gets the apps.
pub fn notify(title: &str, replaces: u32) -> u32 {
    for _ in 0..30 {
        match dbus::notify(title, replaces) {
            Ok(number) => return number,
            Err(error) => log::debug!("No notification yet: {error}"),
        }
        thread::sleep(Duration::from_secs(1));
    }
    replaces
}
