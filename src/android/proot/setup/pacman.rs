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

use super::progress::transfer;
use std::fs;
use std::path::Path;

const MIB: f64 = 1024.0 * 1024.0;
const DATABASES: usize = 4;

#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Phase {
    Start,
    Sync,
    Download,
    Check,
    Install,
    Hooks,
    Done,
}

pub struct Pacman {
    phase: Phase,
    databases: usize,
    packages: usize,
    download_size: u64,
    installed_size: u64,
    checks: usize,
    changed: usize,
    current: String,
    hooks: (usize, usize),
    /// The last line, shown when the command isn't pacman or says nothing we know.
    last: String,
}

/// Seconds each part is expected to take, so the bar moves at a steady pace.
struct Plan {
    sync: f64,
    download: f64,
    check: f64,
    install: f64,
    hooks: f64,
}

impl Default for Pacman {
    fn default() -> Self {
        Self {
            phase: Phase::Start,
            databases: 0,
            packages: 0,
            download_size: 0,
            installed_size: 0,
            checks: 0,
            changed: 0,
            current: String::new(),
            hooks: (0, 0),
            last: String::new(),
        }
    }
}

impl Pacman {
    pub fn line(&mut self, line: &str) {
        let text = line.trim();
        if text.is_empty() {
            return;
        }
        self.last = text.to_string();

        if text.starts_with(":: Synchronizing package databases") {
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
            for verb in ["installing ", "upgrading ", "reinstalling ", "downgrading ", "removing "] {
                if let Some(name) = text.strip_prefix(verb) {
                    self.changed += 1;
                    self.current = name.trim_end_matches("...").to_string();
                    break;
                }
            }
        }
    }

    pub fn downloading(&self) -> bool {
        self.phase == Phase::Download
    }

    fn plan(&self) -> Plan {
        let packages = self.packages.max(1) as f64;
        Plan {
            sync: 6.0,
            download: self.download_size as f64 / MIB / 2.5,
            check: 4.0 + packages * 0.08,
            install: 10.0 + packages * 0.5 + self.installed_size as f64 / MIB / 25.0,
            hooks: 25.0,
        }
    }

    /// Expected seconds for the whole transaction, once pacman has said what it will do.
    pub fn weight(&self) -> Option<f64> {
        (self.packages > 0).then(|| {
            let p = self.plan();
            p.sync + p.download + p.check + p.install + p.hooks
        })
    }

    pub fn fraction(&self, downloaded: u64) -> f64 {
        let p = self.plan();
        let total = p.sync + p.download + p.check + p.install + p.hooks;
        if self.phase == Phase::Done {
            return 1.0;
        }
        let part = |done: f64, of: f64| if of > 0.0 { (done / of).clamp(0.0, 1.0) } else { 0.0 };
        let done = match self.phase {
            Phase::Start => 0.0,
            Phase::Sync => p.sync * part(self.databases as f64, DATABASES as f64),
            Phase::Download => {
                p.sync + p.download * part(downloaded as f64, self.download_size as f64)
            }
            Phase::Check => p.sync + p.download + p.check * part(self.checks as f64, 5.0),
            Phase::Install => {
                p.sync
                    + p.download
                    + p.check
                    + p.install * part(self.changed as f64, self.packages as f64)
            }
            Phase::Hooks => {
                p.sync
                    + p.download
                    + p.check
                    + p.install
                    + p.hooks * part(self.hooks.0 as f64, self.hooks.1 as f64)
            }
            Phase::Done => total,
        };
        if self.packages == 0 && self.phase > Phase::Sync {
            // No plan yet means pacman's output looks different; don't guess.
            return 0.0;
        }
        done / total
    }

    pub fn detail(&self, downloaded: u64, speed: f64) -> String {
        match self.phase {
            Phase::Sync => format!(
                "Updating the package lists ({} of {DATABASES})",
                self.databases.min(DATABASES)
            ),
            Phase::Download => format!(
                "Downloading packages: {}",
                transfer(downloaded, self.download_size, speed)
            ),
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
            Phase::Start => self.last.clone(),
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

