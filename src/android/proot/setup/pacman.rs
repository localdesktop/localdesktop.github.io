//! How far a pacman transaction is, from the lines pacman prints when it isn't on a terminal:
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

use super::progress::Meter;
use std::{cmp::Ordering, fs, path::Path};

const MIB: f64 = 1024.0 * 1024.0;
const DATABASES: usize = 4;

#[derive(Clone, Copy, Default, Eq, Ord, PartialEq, PartialOrd)]
enum Phase {
    #[default]
    Start,
    Sync,
    Download,
    Check,
    Install,
    Hooks,
    Done,
}

#[derive(Default)]
pub struct Pacman {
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
    pub is_offline: bool,
    /// The last one it printed.
    pub error: Option<String>,
}

impl Pacman {
    pub fn line(&mut self, line: &str) {
        let text = line.trim();
        if let Some(error) = text.strip_prefix("error: ") {
            self.is_offline |= error.starts_with("failed retrieving file")
                && !error.contains("URL returned error");
            self.error = Some(error.to_string());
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

    pub fn is_downloading(&self) -> bool {
        self.phase == Phase::Download
    }

    pub fn has_changed_packages(&self) -> bool {
        self.phase >= Phase::Install
    }

    /// Tell it how large its cache is by now, while it downloads.
    pub fn set_cache_size(&mut self, size: u64) {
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
            Phase::Start => String::new(),
        }
    }
}

/// `   480.12 MiB` as bytes.
fn parse_size(text: &str) -> u64 {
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
pub fn cache_size(dir: &Path) -> u64 {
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
