//! Where the files of the Linux system really are, and what its user may do with them.
//!
//! Paths are as Linux sees them, unless they are called `host`: those are Android's.

use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
};

use super::network;
use crate::{
    android::{
        bridges::{self, Bridge, MEDIA},
        proot::account::{self, Account},
    },
    core::config::arch_fs_root,
};

/// More symlinks than this in a path lead in circles.
const MAX_LINKS: u32 = 40;
const WRITE: u32 = 0o2;
const LIST: u32 = 0o5;

/// What Linux sees of Android's system as it is there, and what neither of them sees.
const SAME: [&str; 6] = [
    "/dev",
    "/proc",
    "/sys",
    "/storage",
    "/mnt/media_rw",
    network::ROOT,
];

/// On Android's storage, also on a card or a stick. There are no owners, modes and links there.
pub fn is_android(host: &Path) -> bool {
    let places = ["/sdcard", "/storage", "/mnt/media_rw"];
    places.iter().any(|it| host.starts_with(it))
}

/// PRoot's own files: owners and modes, and files with hard links.
pub fn is_hidden(name: &str) -> bool {
    name.starts_with(".proot")
}

pub struct Linux {
    pub user: Account,
    pub home: PathBuf,
    /// Where Android's shared storage shows up.
    pub shared: Vec<PathBuf>,
    /// PRoot writes it in different ways.
    roots: Vec<PathBuf>,
}

impl Linux {
    pub fn new() -> Option<Self> {
        let user = account::current()?;
        let home = PathBuf::from(&user.home);
        let shared = vec![home.join("Android"), "/android".into()];
        let root = PathBuf::from(arch_fs_root());
        let roots = fs::canonicalize(&root).into_iter().chain([root]).collect();
        Some(Self {
            user,
            home,
            shared,
            roots,
        })
    }

    pub fn trash(&self) -> PathBuf {
        self.home.join(".local/share/Trash/files")
    }

    /// What `process::arch` shows to Linux in place of its own folders.
    fn mounted(&self, real: &Path) -> Option<PathBuf> {
        let shared = self.shared.iter().map(|it| (it.as_path(), "/sdcard"));
        let fonts = (Path::new("/usr/share/fonts/android"), "/system/fonts");
        let system = SAME.map(|it| (Path::new(it), it));
        shared.chain([fonts]).chain(system).find_map(|(at, host)| {
            let rest = real.strip_prefix(at).ok()?;
            Some(
                Path::new(host)
                    .components()
                    .chain(rest.components())
                    .collect(),
            )
        })
    }

    pub fn is_shared(&self, real: &Path) -> bool {
        is_android(&self.host_of(real))
    }

    /// Android doesn't let us in there.
    pub fn is_closed(&self, path: &Path) -> bool {
        !Bridge::Files.is_on() && self.is_shared(&self.real(path))
    }

    /// In a card or stick that is gone.
    pub fn is_unplugged(&self, path: &Path) -> bool {
        let volumes = Path::new(MEDIA).join(&self.user.name);
        let mut there = bridges::volumes().into_iter();
        path != volumes && path.starts_with(volumes) && !there.any(|it| path.starts_with(it.path))
    }

    /// Where a path without symlinks is on Android.
    pub fn host_of(&self, real: &Path) -> PathBuf {
        self.mounted(real).unwrap_or_else(|| {
            let names = real.components().skip(1);
            Path::new(arch_fs_root())
                .components()
                .chain(names)
                .collect()
        })
    }

    /// The other way round.
    pub fn seen(&self, host: &Path) -> PathBuf {
        let places = [(arch_fs_root(), "/"), ("/sdcard", "/android")];
        let mut seen = places.iter().filter_map(|(at, seen)| {
            let rest = host.strip_prefix(at).ok()?;
            Some(Path::new(seen).join(rest))
        });
        seen.next().unwrap_or_else(|| host.to_owned())
    }

    /// Follow all symlinks. Android can't: it would look for their targets in its own system.
    pub fn real(&self, path: &Path) -> PathBuf {
        let names = |path: &Path| -> Vec<_> {
            let names = path.components().rev();
            let names =
                names.filter(|it| matches!(it, Component::Normal(_) | Component::ParentDir));
            names.map(|it| it.as_os_str().to_owned()).collect()
        };
        let mut real = PathBuf::from("/");
        let mut rest = names(path);
        let mut links = 0;
        while let Some(name) = rest.pop() {
            if name == ".." {
                real.pop();
                continue;
            }
            real.push(name);
            if self.mounted(&real).is_some() || links == MAX_LINKS {
                continue;
            }
            if let Ok(target) = fs::read_link(self.host_of(&real)) {
                links += 1;
                let target = self.without_root(&target).unwrap_or(target);
                match target.is_absolute() {
                    true => real = "/".into(),
                    false => _ = real.pop(),
                }
                rest.extend(names(&target));
            }
        }
        real
    }

    /// Hard links lead to where the file is on Android.
    fn without_root(&self, target: &Path) -> Option<PathBuf> {
        let rest = self
            .roots
            .iter()
            .find_map(|root| target.strip_prefix(root).ok())?;
        Some(Path::new("/").join(rest))
    }

    /// Where the file itself is on Android, even if it is a symlink.
    pub fn host(&self, path: &Path) -> PathBuf {
        match (path.parent(), path.file_name()) {
            (Some(folder), Some(name)) => self.host_of(&self.real(folder).join(name)),
            _ => self.host_of(path),
        }
    }

    /// Where its content is on Android.
    pub fn content(&self, path: &Path) -> PathBuf {
        self.host_of(&self.real(path))
    }

    /// This path, or one with a number if the name is taken.
    pub fn free(&self, path: &Path) -> PathBuf {
        let host = super::jobs::free(&self.host(path));
        path.with_file_name(host.file_name().unwrap_or_default())
    }

    /// Mode and owner, if Linux ever set them.
    pub fn record(&self, host: &Path) -> Option<(u32, u32)> {
        if !host.starts_with(arch_fs_root()) {
            return None;
        }
        let record = fs::read_to_string(account::owner_record(host)).ok()?;
        let mut lines = record.lines();
        let mode = u32::from_str_radix(lines.next()?, 8).ok()?;
        Some((mode, lines.next()?.parse().ok()?))
    }

    fn permits(&self, (mode, owner): (u32, u32), want: u32) -> bool {
        let mode = if owner == self.user.uid {
            mode >> 6
        } else {
            mode
        };
        mode & want == want
    }

    pub fn may_list(&self, folder: &Path) -> bool {
        let record = self.record(&self.content(folder));
        record.is_none_or(|it| self.permits(it, LIST))
    }

    /// Whether files can be added to a folder, and taken away.
    pub fn may_change(&self, folder: &Path) -> bool {
        let real = self.real(folder);
        let own = [&self.home, Path::new("/tmp"), Path::new("/var/tmp")];
        match self.record(&self.host_of(&real)) {
            _ if self.is_shared(&real) || network::server(&real).is_some() => true,
            _ if self.mounted(&real).is_some() => false,
            Some(record) => self.permits(record, WRITE),
            None => own.iter().any(|it| real.starts_with(it)),
        }
    }

    /// Whether it can be renamed, moved and deleted.
    pub fn may_move(&self, path: &Path) -> bool {
        let folder = path
            .parent()
            .filter(|_| !self.shared.iter().any(|it| it == path));
        folder.is_some_and(|it| self.may_change(it))
    }

    /// Give a new file to the user.
    pub fn own(&self, host: &Path, mode: u32) -> io::Result<()> {
        if !host.starts_with(arch_fs_root()) {
            return Ok(());
        }
        // Without these we couldn't use it ourselves.
        fs::set_permissions(host, fs::Permissions::from_mode(mode | 0o600))?;
        account::own(host, mode, self.user.uid)
    }

    /// The mode Linux shows.
    pub fn mode(&self, host: &Path) -> u32 {
        match self.record(host) {
            Some((mode, _)) => mode,
            None => fs::metadata(host).map_or(0, |it| it.permissions().mode() & 0o777),
        }
    }

    /// Make an empty file or folder.
    pub fn create(&self, host: &Path, is_folder: bool) -> io::Result<()> {
        match is_folder {
            true => self.create_folder(host, 0o755),
            false => fs::File::create_new(host).and_then(|_| self.own(host, 0o644)),
        }
    }

    pub fn create_folder(&self, host: &Path, mode: u32) -> io::Result<()> {
        fs::create_dir(host)?;
        self.own(host, mode)
    }

    /// With all the folders above it.
    pub fn create_folders(&self, host: &Path) -> io::Result<()> {
        if host.is_dir() {
            return Ok(());
        }
        if let Some(above) = host.parent() {
            self.create_folders(above)?;
        }
        self.create_folder(host, 0o700)
    }
}
