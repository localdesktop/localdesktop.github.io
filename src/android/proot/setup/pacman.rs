//! Runs pacman, and tells how far it is, from the lines it prints when it isn't on a terminal:
//!
//! ```text
//! :: Synchronizing package databases...
//!  core downloading...
//! Packages (212) ...
//! Total Download Size:   480.12 MiB
//! Total Installed Size:  1890.40 MiB
//! :: Retrieving packages...
//!  gtk3-1:3.24.49-1-aarch64 downloading...
//! checking keyring...
//! :: Processing package changes...
//! installing gtk3...
//! :: Running post-transaction hooks...
//! (12/22) Updating icon theme caches...
//! ```
//!
//! pacman prints no byte counts there, so download progress comes from the size of its cache
//! folder instead (see [`cache_size`]).

use super::{
    mend_package_records,
    progress::{megabytes, Meter},
    NO_EXTRACT, OFFLINE, PACMAN_COPY,
};
use crate::{
    android::proot::process::{arch, read_lines},
    core::config::arch_fs_root,
};
use std::{
    cell::Cell,
    cmp::Ordering,
    fs::{self, File},
    path::Path,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Mutex,
    },
    thread,
    time::Duration,
};

const MIB: f64 = 1024.0 * 1024.0;
const DATABASES: usize = 4;

/// A file in the copy of pacman, unless the setup made it: then the desktop starts, and the queue in
/// `apps.rs` finishes what was cut short.
pub const IN_BACKGROUND: &str = "in-background";

/// A file in the copy while no package is half changed. The copies of older versions don't have it.
pub const UNTOUCHED: &str = "untouched";

/// Ends a transaction for `Pacman::line`. Packages print lines with an arrow too.
const END: &str = "==> pacman is done";

/// What packages are downloaded to and built in takes as much room as the apps. While someone else
/// installs, it stays.
pub const CLEAN: &str = "
[ -e /var/lib/pacman/db.lck ] || rm -rf /var/cache/pacman/pkg/* /var/cache/localdesktop
";

/// Run shell commands as root, with these two for packages:
/// - `pacman` is a copy of the real one, which may not start again if it is killed while it upgrades
///   itself. So it stays until everything is done.
/// - `upgrade` upgrades everything, and installs what it is given.
pub fn run(
    commands: &str,
    in_background: bool,
    log: impl Fn(&str),
    report: impl Fn(&Pacman) + Sync,
) -> Result<(), String> {
    mend_package_records();
    let root = Path::new(arch_fs_root());
    let copy = root.join(PACMAN_COPY);
    let untouched = copy.join(UNTOUCHED);
    let cut_short = copy.exists() && !untouched.exists();
    if !cut_short {
        let _ = fs::create_dir_all(&copy).and_then(|_| File::create(&untouched));
    }
    let mark = copy.join(IN_BACKGROUND);
    if !in_background {
        let _ = fs::remove_file(mark);
    } else if !cut_short {
        let _ = File::create(mark);
    }
    // If Android ended us in the middle of a package, its files are there, but nobody owns them:
    // hence --overwrite, which only -S and -U know. The scripts of others get this pacman too.
    //
    // --ask 4 says yes to replacing pipewire-pulse, which PulseAudio can't be next to. An empty
    // package that needs it would stop that, so it goes first.
    //
    // pacman downloads into a new folder every time, and only finds what is outside of those.
    //
    // The hooks of an install that was cut short never ran: installing the packages they
    // come from again runs them. Only an `upgrade` finishes it, so a removal keeps the copy.
    //
    // Older versions held PipeWire back, which breaks an upgrade.
    let script = format!(
        "exec 2>&1
        set -e
        export copy=/{PACMAN_COPY}
        cut_short={cut_short}
        pacman() {{
            case $1 in -[SU]*) set -- --overwrite '*' \"$@\" ;; esac
            stdbuf -oL $copy/ld-linux-aarch64.so.1 --library-path $copy $copy/pacman \
                --noconfirm \"$@\" && echo '{END}' >&2
        }}
        export -f pacman
        pacman -V > /dev/null 2>&1 || {{
            mkdir -p $copy
            cp -L /usr/bin/pacman $(ldd /usr/bin/pacman | sed -n 's/.*=> \\(.*\\) (.*/\\1/p') $copy
        }}
        upgrade() {{
            sed -i -E -e 's|^#NoExtract .*|NoExtract = {NO_EXTRACT}|' \
                -e '/^IgnorePkg/s/ [^ ]*(pipewire|wireplumber)[^ ]*//g' /etc/pacman.conf
            pacman -Rdd pulse-native-provider > /dev/null 2>&1 || true
            (cd /var/cache/pacman/pkg && rm -f download-*/*.part && mv download-*/* .) 2> /dev/null || true
            pacman -Syu --needed --ask 4 --assume-installed qt6-webengine \"$@\"
            $cut_short && pacman -S $(pacman -Qqo /usr/share/libalpm/hooks/*) &&
                touch $copy/{UNTOUCHED} || true
            cut_short=false
        }}
        {commands}
        cd /
        sync
        {CLEAN}
        $cut_short || rm -rf $copy"
    );
    let mut child = arch(&script, None)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let pacman = Mutex::new(Pacman {
        process: child.id(),
        ..Default::default()
    });
    let running = AtomicBool::new(true);
    thread::scope(|scope| {
        scope.spawn(|| {
            let folders = ["var/cache/pacman/pkg", "var/cache/localdesktop"];
            while running.load(Relaxed) {
                let mut pacman = pacman.lock().unwrap();
                if matches!(pacman.phase, Phase::Fetch | Phase::Download) {
                    let sizes = folders.map(|it| cache_size(&root.join(it)));
                    pacman.set_cache_size(sizes.iter().sum());
                }
                report(&pacman);
                drop(pacman);
                thread::sleep(Duration::from_millis(250));
            }
        });
        let removed = Cell::new(false);
        let _ = read_lines(&mut child, |line| {
            log(&line);
            let mut pacman = pacman.lock().unwrap();
            let could_stop = pacman.can_stop();
            pacman.line(&line);
            match (could_stop, pacman.can_stop()) {
                (true, false) => removed.set(fs::remove_file(&untouched).is_ok()),
                (false, true) if removed.get() => drop(File::create(&untouched)),
                _ => {}
            }
            report(&pacman);
        });
        running.store(false, Relaxed);
    });
    let ended = child.wait();
    if ended.as_ref().is_ok_and(|it| it.success()) {
        return Ok(());
    }
    let pacman = pacman.into_inner().unwrap();
    if untouched.exists() {
        // Nothing to finish.
        let _ = fs::remove_dir_all(&copy);
    }
    Err(match (pacman.is_offline, pacman.error, ended) {
        (true, ..) => OFFLINE.into(),
        (_, Some(error), _) if error.contains("disk space") || error.contains("writing") => {
            "There isn't enough free space".into()
        }
        (_, Some(error), _) => error,
        (.., Ok(status)) => format!("pacman stopped ({status})"),
        (.., Err(error)) => error.to_string(),
    })
}

#[derive(Clone, Copy, Default, Eq, Ord, PartialEq, PartialOrd)]
enum Phase {
    #[default]
    Start,
    /// Between two transactions, such as while a package is built.
    Prepare,
    /// Something that isn't in the repositories.
    Fetch,
    Sync,
    Download,
    Check,
    Install,
    Hooks,
    Done,
}

#[derive(Default)]
pub struct Pacman {
    process: u32,
    phase: Phase,
    databases: usize,
    packages: usize,
    download_size: u64,
    installed_size: u64,
    /// The size of its cache when it began to download.
    cached: Option<u64>,
    downloaded: Meter,
    checks: usize,
    changed: usize,
    current: String,
    hooks: (usize, usize),
    /// It couldn't reach the servers.
    is_offline: bool,
    /// The last one it printed.
    error: Option<String>,
}

impl Pacman {
    pub fn line(&mut self, line: &str) {
        let text = line.trim();
        if let Some(error) = text.strip_prefix("error: ") {
            self.is_offline |= error.starts_with("failed retrieving file")
                && !error.contains("URL returned error");
            self.error = Some(error.to_string());
        } else if let Some((code, error)) = text
            .split_once("curl: (")
            .and_then(|it| it.1.split_once(") "))
        {
            // Maybe behind its progress. 22 is an answer of the server, 23 a full disk.
            self.is_offline |= !matches!(code, "22" | "23");
            self.error = Some(error.to_string());
        } else if let Some(error) = text.strip_prefix("==> ERROR: ") {
            self.error.get_or_insert(error.to_string());
        } else if let Some(step) = text
            .strip_prefix("==>")
            .filter(|_| text == END || self.can_stop())
        {
            // From makepkg and our own scripts.
            let step = step.trim();
            let (phase, current) = match step.split(' ').next() {
                Some("Downloading" | "Retrieving") => (Phase::Fetch, ""),
                Some("Waiting") => (Phase::Prepare, step),
                _ => (Phase::Prepare, "Preparing"),
            };
            *self = Self {
                process: self.process,
                phase,
                current: current.into(),
                ..Default::default()
            };
        } else if text.starts_with(":: Synchronizing package databases") {
            self.phase = Phase::Sync;
        } else if text.starts_with(":: Retrieving packages") {
            self.phase = Phase::Download;
        } else if text.starts_with(":: Processing package changes") {
            self.phase = Phase::Install;
        } else if text.starts_with(":: Running post-transaction hooks") {
            self.phase = Phase::Hooks;
        } else if text.starts_with("there is nothing to do") {
            self.phase = Phase::Done;
        } else if let Some(count) = text
            .strip_prefix("these ")
            .and_then(|rest| rest.split_once(" paths will be fetched"))
        {
            // Nix tells what it gets like this, and then each with a line.
            self.phase = Phase::Fetch;
            self.changed = 0;
            self.packages = count.0.parse().unwrap_or(0);
        } else if text.starts_with("copying path '") {
            self.changed += 1;
        } else if let Some(count) = text
            .strip_prefix("Packages (")
            .and_then(|rest| rest.split(')').next())
        {
            self.packages = count.parse().unwrap_or(0);
        } else if let Some(size) = text.strip_prefix("Total Download Size:") {
            self.download_size = parse_size(size);
        } else if let Some(size) = text.strip_prefix("Total Installed Size:") {
            self.installed_size = parse_size(size);
        } else if self.phase == Phase::Sync
            && (text.ends_with(" downloading...") || text.ends_with(" is up to date"))
        {
            self.databases += 1;
        } else if text.starts_with("checking ") && self.packages > 0 && self.phase <= Phase::Check {
            self.phase = Phase::Check;
            self.checks += 1;
        } else if self.phase == Phase::Hooks {
            if let Some((done, total)) = parse_counter(text) {
                self.hooks = (done, total);
            }
        } else if self.phase == Phase::Install {
            for verb in [
                "installing ",
                "upgrading ",
                "reinstalling ",
                "downgrading ",
                "removing ",
            ] {
                if let Some(name) = text.strip_prefix(verb) {
                    self.changed += 1;
                    self.current = name.trim_end_matches("...").to_string();
                    break;
                }
            }
        }
    }

    /// It isn't changing packages right now.
    pub fn can_stop(&self) -> bool {
        !matches!(self.phase, Phase::Install | Phase::Hooks)
    }

    /// All that it started ends with PRoot.
    pub fn stop(&self) {
        unsafe { libc::kill(self.process as i32, libc::SIGKILL) };
    }

    /// Tell it how large its cache is by now, while it downloads.
    fn set_cache_size(&mut self, size: u64) {
        let before = *self.cached.get_or_insert(size);
        self.downloaded.set(size.saturating_sub(before));
    }

    /// The seconds each phase is expected to take, so the bar moves at a steady pace, and how much
    /// of it is done if that is where pacman is.
    fn plan(&self) -> [(Phase, f64, f64); 5] {
        let part = |done: usize, of: usize| (done as f64 / of.max(1) as f64).min(1.0);
        let packages = self.packages as f64;
        let download = self.download_size as f64 / MIB / 2.5;
        let install = 10.0 + packages * 0.5 + self.installed_size as f64 / MIB / 25.0;
        let downloaded = part(self.downloaded.done as usize, self.download_size as usize);
        [
            (Phase::Sync, 6.0, part(self.databases, DATABASES)),
            (Phase::Download, download, downloaded),
            (Phase::Check, 4.0 + packages * 0.08, part(self.checks, 5)),
            (Phase::Install, install, part(self.changed, self.packages)),
            (Phase::Hooks, 25.0, part(self.hooks.0, self.hooks.1)),
        ]
    }

    /// Expected seconds for the whole transaction, once pacman has said what it will do.
    pub fn weight(&self) -> Option<f64> {
        let seconds = self.plan().iter().map(|(_, seconds, _)| seconds).sum();
        (self.packages > 0).then_some(seconds)
    }

    pub fn fraction(&self) -> f64 {
        let Some(total) = self.weight() else {
            return 0.0;
        };
        if self.phase == Phase::Fetch {
            return (self.changed as f64 / self.packages as f64).min(1.0);
        }
        let done = self
            .plan()
            .map(|(phase, seconds, part)| match phase.cmp(&self.phase) {
                Ordering::Less => seconds,
                Ordering::Equal => seconds * part,
                Ordering::Greater => 0.0,
            });
        done.iter().sum::<f64>() / total
    }

    pub fn detail(&self) -> String {
        match self.phase {
            Phase::Prepare => self.current.clone(),
            Phase::Fetch if self.packages > 0 => format!(
                "Downloading {} of {}",
                self.changed.min(self.packages),
                self.packages
            ),
            Phase::Fetch => format!("Downloading, {}", megabytes(self.downloaded.done)),
            Phase::Sync => format!(
                "Updating the package lists ({} of {DATABASES})",
                self.databases.min(DATABASES)
            ),
            Phase::Download => self.downloaded.describe(self.download_size),
            Phase::Check => "Checking the packages".to_string(),
            Phase::Install if !self.current.is_empty() => format!(
                "Installing {} of {}: {}",
                self.changed.min(self.packages),
                self.packages,
                self.current
            ),
            Phase::Install => "Installing".to_string(),
            Phase::Hooks if self.hooks.1 > 0 => {
                format!("Finishing up ({} of {})", self.hooks.0, self.hooks.1)
            }
            Phase::Hooks => "Finishing up".to_string(),
            Phase::Done => "Everything is already installed".to_string(),
            Phase::Start => "Preparing".to_string(),
        }
    }
}

/// `   480.12 MiB` as bytes.
pub fn parse_size(text: &str) -> u64 {
    let mut parts = text.split_whitespace();
    let number: f64 = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0.0);
    let unit = match parts.next().unwrap_or("B") {
        "KiB" => 1024.0,
        "MiB" => MIB,
        "GiB" => MIB * 1024.0,
        _ => 1.0,
    };
    (number * unit) as u64
}

/// `(12/22) Updating icon theme caches...` as `(12, 22)`.
fn parse_counter(text: &str) -> Option<(usize, usize)> {
    let inner = text.strip_prefix('(')?.split(')').next()?;
    let (done, total) = inner.split_once('/')?;
    Some((done.trim().parse().ok()?, total.trim().parse().ok()?))
}

/// Bytes in pacman's package cache, including files still downloading.
fn cache_size(dir: &Path) -> u64 {
    fn walk(dir: &Path, depth: u8) -> u64 {
        let Ok(entries) = fs::read_dir(dir) else {
            return 0;
        };
        entries
            .flatten()
            .map(|entry| match entry.metadata() {
                Ok(meta) if meta.is_file() => meta.len(),
                Ok(meta) if meta.is_dir() && depth > 0 => walk(&entry.path(), depth - 1),
                _ => 0,
            })
            .sum()
    }
    walk(dir, 1)
}
