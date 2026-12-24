//! Apps that the user can pick during setup. They install in the background once the desktop runs, so
//! it doesn't have to wait for them.

use super::{
    account,
    process::{arch, run_logged},
};
use crate::{android::desktop::dbus, core::config::arch_fs_root};
use serde::Serialize;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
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

/// In groups. All of them run without a sandbox, FUSE and systemd.
pub const APPS: &[(&str, &[App])] = &[
    (
        "Terminal",
        &[
            App {
                install: "aur $id; get base-devel",
                ..aur("paru-bin", "paru", "AUR", 109)
            },
            get("neovim", "Neovim", "Editor", 9),
            get("tmux", "tmux", "Split screen", 1),
        ],
    ),
    (
        "Internet",
        &[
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
            get("libreoffice-fresh", "LibreOffice", "Documents", 186),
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
        "Development",
        &[
            App {
                install: r#"
latest=https://github.com/rokartur/rscode/releases/latest/download/linux-arm64.json
url=$(curl -fsSL $latest | sed -n 's/.*"url": "\(.*\)\.tar\.gz".*/\1.pacman/p')
curl -fsSL -o rscode.pacman "$url"
get git
pacman -U rscode.pacman"#,
                ..get("rscode", "RS Code", "Code editor", 223)
            },
            aur("visual-studio-code-bin", "VS Code", "Code editor", 237),
            get("npm", "Node.js", "JavaScript", 21),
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
curl -fsSL -o install.sh https://persistent.oaistatic.com/codex-app-prod/linux/install-arch.sh
bash install.sh"#,
                ..get("chatgpt-bin", "Codex", "ChatGPT", 570)
            },
            aur("antigravity", "Antigravity", "Google", 226),
            aur("opencode-desktop-bin", "OpenCode", "Open source", 148),
        ],
    ),
];

/// What the commands above build on, as root and with `$user` and `$id`. Building a package needs no
/// password this way.
const TOOLS: &str = r#"
exec 2>&1
set -e
until curl -fsSIo /dev/null http://mirror.archlinuxarm.org; do sleep 20; done
while [ -e /var/lib/pacman/db.lck ]; do sleep 2; done
dir=/var/cache/localdesktop
# Its packages take as much room as the apps. While someone else installs, they stay.
trap 'rm -rf $dir; [ -e /var/lib/pacman/db.lck ] || rm -rf /var/cache/pacman/pkg/*' EXIT
rm -rf $dir
install -d -o $user $dir
cd $dir
export TMPDIR=$dir

# If Android ended us in the middle of a package, its files are there, but nobody owns them. This is
# also what the scripts of others get.
pacman() {
    command pacman --noconfirm --noprogressbar --overwrite '*' "$@"
}
export -f pacman

# In two steps, or --asdeps would also count for the apps that are upgraded.
get() {
    pacman -Syu
    pacman -S --needed "$@"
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
"#;

/// What is still to install, one id per line.
fn queue() -> PathBuf {
    Path::new(arch_fs_root()).join("etc/localdesktop/apps")
}

pub fn pick(ids: &[String]) -> io::Result<()> {
    fs::create_dir_all(queue().with_file_name(""))?;
    fs::write(queue(), ids.join("\n"))
}

/// Install what is left of the picks. If the app is closed before that is done, the next start goes
/// on with it.
pub fn install_picks() {
    static RUNNING: Mutex<()> = Mutex::new(());
    let (Ok(_running), Some(account)) = (RUNNING.try_lock(), account::current()) else {
        return;
    };
    let ids = fs::read_to_string(queue()).unwrap_or_default();
    let mut ids: Vec<_> = ids.lines().map(String::from).collect();
    while let Some(id) = ids.first() {
        if let Some(app) = APPS.iter().flat_map(|it| it.1).find(|it| it.id == id) {
            let notice = notify(&format!("Installing {}", app.name), 0);
            let script = format!("user={}\nid={id}\n{TOOLS}\n{}", account.name, app.install);
            // Twice, because the connection may only be gone for a moment.
            let is_ready = (0..2).any(|_| {
                let ended = run_logged(arch(&script, None), |line| log::info!("{line}"));
                ended.is_ok_and(|it| it.success())
            });
            let result = if is_ready {
                format!("{} is ready", app.name)
            } else {
                format!("Couldn't install {}", app.name)
            };
            log::info!("{result}");
            notify(&result, notice);
        }
        ids.remove(0);
        if let Err(error) = pick(&ids) {
            return log::error!("Failed to save which apps are left: {error}");
        }
    }
}

/// The desktop may still be starting. One without notifications only gets the apps.
fn notify(title: &str, replaces: u32) -> u32 {
    for _ in 0..30 {
        match dbus::notify(title, replaces) {
            Ok(number) => return number,
            Err(error) => log::debug!("No notification yet: {error}"),
        }
        thread::sleep(Duration::from_secs(1));
    }
    replaces
}
