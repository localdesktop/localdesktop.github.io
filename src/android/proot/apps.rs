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
    pub id: &'static str,
    pub name: &'static str,
    /// What it is.
    pub about: &'static str,
    /// The megabytes to download.
    pub download: u32,
    /// Installs it, with the functions of [`TOOLS`].
    #[serde(skip)]
    install: &'static str,
}

pub const APPS: &[App] = &[
    App {
        id: "paru",
        name: "paru",
        about: "AUR",
        download: 109,
        install: "aur paru-bin; get base-devel",
    },
    App {
        id: "rscode",
        name: "RS Code",
        about: "Code editor",
        download: 226,
        install: r#"
latest=https://github.com/rokartur/rscode/releases/latest/download/linux-arm64.json
url=$(curl -fsSL $latest | sed -n 's/.*"url": "\(.*\)\.tar\.gz".*/\1.pacman/p')
curl -fsSL -o rscode.pacman "$url"
get git
pacman -U rscode.pacman"#,
    },
    App {
        id: "claude",
        name: "Claude Desktop",
        about: "AI",
        download: 179,
        install: "aur claude-desktop",
    },
    App {
        id: "codex",
        name: "Codex",
        about: "AI",
        download: 570,
        install: r#"
curl -fsSL -o install.sh https://persistent.oaistatic.com/codex-app-prod/linux/install-arch.sh
bash install.sh"#,
    },
    App {
        id: "antigravity",
        name: "Antigravity",
        about: "AI",
        download: 226,
        install: "aur antigravity",
    },
    App {
        id: "opencode",
        name: "OpenCode",
        about: "AI",
        download: 148,
        install: "aur opencode-desktop-bin",
    },
];

/// What the commands above build on, as root and with `$user`. Building a package needs no
/// password this way.
const TOOLS: &str = r#"
exec 2>&1
set -e
until curl -fsSIo /dev/null http://mirror.archlinuxarm.org; do sleep 20; done
while [ -e /var/lib/pacman/db.lck ]; do sleep 2; done
dir=/var/cache/localdesktop
trap 'rm -rf $dir' EXIT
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

get() {
    pacman -Syu --needed "$@"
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
        if let Some(app) = APPS.iter().find(|it| it.id == id) {
            let notice = notify(&format!("Installing {}", app.name), 0);
            let script = format!("user={}\n{TOOLS}\n{}", account.name, app.install);
            let ended = run_logged(arch(&script, None), |line| log::info!("{line}"));
            let result = if ended.is_ok_and(|it| it.success()) {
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
