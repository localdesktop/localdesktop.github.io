//! The Linux user the desktop runs as.

use super::process::arch;
use crate::core::config::arch_fs_root;
use std::{
    ffi::OsString,
    fs,
    io::{self, Write},
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::{Output, Stdio},
};

/// Arch Linux ARM comes with this user, and everyone knows its password.
const STOCK_USER: &str = "alarm";

/// Users and groups that Arch Linux ARM and the desktop's packages have.
const TAKEN: &str = "adm alarm alpm audio avahi bin clock colord daemon dbus dhcpcd disk empower \
    floppy ftp games geoclue groups http input kmem kvm lock log lp mail mem network nobody \
    optical polkitd power proc pulse pulse-access render rfkill root rtkit scanner sgx smmsp \
    storage sys systemd-coredump systemd-imds systemd-journal systemd-journal-remote \
    systemd-network systemd-oom systemd-resolve systemd-timesync tss tty users utmp uucp uuidd \
    video wheel";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub uid: u32,
    /// As Linux sees it, such as `/home/teddy`.
    pub home: String,
}

impl Account {
    /// The home folder as Android sees it.
    pub fn home_dir(&self) -> PathBuf {
        Path::new(arch_fs_root()).join(self.home.trim_start_matches('/'))
    }
}

/// The first normal user in `/etc/passwd`. There is none before setup made one.
pub fn current() -> Option<Account> {
    let passwd = fs::read_to_string(format!("{}/etc/passwd", arch_fs_root())).ok()?;
    passwd.lines().find_map(|line| {
        let fields: Vec<_> = line.split(':').collect();
        let [name, _, uid, _, _, home, shell] = fields[..] else {
            return None;
        };
        let uid = uid.parse().ok()?;
        let normal = (1000..60000).contains(&uid) && !shell.ends_with("nologin");
        (normal && name != STOCK_USER).then(|| Account {
            name: name.to_string(),
            uid,
            home: home.to_string(),
        })
    })
}

/// What is wrong with a new name or password. The setup screen checks the same, except for the
/// taken names.
pub fn check(name: &str, password: &str) -> Result<(), &'static str> {
    if !name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_') {
        Err("Start with a letter")
    } else if !name
        .chars()
        .all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_' | '-'))
    {
        Err("Only a-z, 0-9, _ and -")
    } else if name.len() > 32 {
        Err("At most 32 letters")
    } else if TAKEN.split_whitespace().any(|taken| taken == name) {
        Err("This name is taken")
    } else if password.is_empty() || password.contains(char::is_control) {
        Err("Choose a password")
    } else {
        Ok(())
    }
}

/// Run a script that reads the passwords, so that they aren't among its arguments.
fn run(script: &str, passwords: &str) -> io::Result<Output> {
    let mut child = arch(script, None)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(passwords.as_bytes())?;
    }
    child.wait_with_output()
}

/// Make the user. Root gets the same password, so that `su` takes it like `sudo` does.
pub fn create(name: &str, password: &str) -> Result<Account, String> {
    // The shell comes last: until then the user doesn't count, and a new try starts over.
    let script = format!(
        "userdel {STOCK_USER}
        [ \"$(id -u {name})\" -lt 1000 ] || userdel {name}
        useradd -MU -G wheel,audio,video,input -s /usr/bin/nologin {name} &&
            chpasswd && usermod -s /bin/bash {name}"
    );
    let passwords = format!("root:{password}\n{name}:{password}\n");
    let output = run(&script, &passwords).map_err(|error| error.to_string())?;
    current()
        .filter(|_| output.status.success())
        .ok_or_else(|| {
            let errors = String::from_utf8_lossy(&output.stderr);
            errors
                .lines()
                .last()
                .unwrap_or("Linux refused it")
                .to_string()
        })
}

/// Give the user and root a new password. It doesn't take the old one, or a forgotten password
/// could never be changed. Linux apps can't get here: only the device's owner can press the button.
pub fn change_password(account: &Account, new: &str) -> Result<(), &'static str> {
    let passwords = format!("root:{new}\n{}:{new}\n", account.name);
    match run("chpasswd", &passwords) {
        Ok(output) if output.status.success() => Ok(()),
        _ => Err("Linux refused it"),
    }
}

/// Make the user's home folder out of root's: older versions ran the desktop as root. Nothing of
/// value is in there on a new install.
pub fn move_in(account: &Account) -> io::Result<()> {
    let (old, new) = (Path::new(arch_fs_root()).join("root"), account.home_dir());
    if new.exists() {
        return Ok(());
    }
    let skel = fs::read_dir(format!("{}/etc/skel", arch_fs_root()));
    for file in skel.into_iter().flatten().flatten() {
        let copy = old.join(file.file_name());
        if !is_owner_record(&file) && !copy.exists() {
            // Not for folders, which are rare in there.
            let _ = fs::copy(file.path(), copy);
        }
    }
    let real = fs::canonicalize(arch_fs_root())?;
    let home = account.home.trim_start_matches('/');
    let moves = [Path::new(arch_fs_root()), &real, Path::new("/")]
        .map(|root| (root.join("root"), root.join(home)));
    hand_over(&old, &moves, account.uid)?;
    own(&new, 0o700, account.uid)?;
    // Last, so that a start that was cut short does all of it again.
    fs::rename(&old, &new)?;
    fs::create_dir(&old)?;
    own(&old, 0o700, 0)
}

/// Give everything in a folder of root to the user, before the folder moves. That needs no
/// `chown`: PRoot keeps owners in its own files. Symlinks with absolute paths follow the move.
fn hand_over(folder: &Path, moves: &[(PathBuf, PathBuf)], uid: u32) -> io::Result<()> {
    let give = |record: &Path| match fs::read_to_string(record) {
        Ok(text) if text.ends_with("\n0\n0\n") => fs::write(
            record,
            text.replace("\n0\n0\n", &format!("\n{uid}\n{uid}\n")),
        ),
        _ => Ok(()),
    };
    for entry in fs::read_dir(folder)?.collect::<io::Result<Vec<_>>>()? {
        let (path, kind) = (entry.path(), entry.file_type()?);
        if kind.is_dir() {
            hand_over(&path, moves, uid)?;
        } else if let Some(file) = hard_link(&path) {
            give(&owner_record(&file))?;
        } else if kind.is_symlink() {
            let target = fs::read_link(&path)?;
            let moved = moves
                .iter()
                .find_map(|(old, new)| Some(new.join(target.strip_prefix(old).ok()?)));
            if let Some(moved) = moved {
                let link = folder.join(".proot-moving");
                let _ = fs::remove_file(&link);
                symlink(moved, &link)?;
                fs::rename(link, path)?;
            }
        } else if is_owner_record(&entry) {
            give(&path)?;
        }
    }
    Ok(())
}

/// Where PRoot keeps the owner and mode of a file (see `proot/tracer/src/ext/fake_id0/meta.rs`).
const OWNER_RECORD: &str = ".proot-meta-file.";

pub(crate) fn is_owner_record(entry: &fs::DirEntry) -> bool {
    entry
        .file_name()
        .to_string_lossy()
        .starts_with(OWNER_RECORD)
}

pub fn own(path: &Path, mode: u32, uid: u32) -> io::Result<()> {
    match fs::write(owner_record(path), format!("{mode:o}\n{uid}\n{uid}\n")) {
        // PRoot does without one too if the name is that long.
        Err(error) if error.kind() == io::ErrorKind::InvalidFilename => Ok(()),
        result => result,
    }
}

/// The file behind a hard link: PRoot keeps those as symlinks to where it hides that file (see
/// `proot/tracer/src/ext/link2symlink.rs`).
pub fn hard_link(path: &Path) -> Option<PathBuf> {
    let file = fs::read_link(path).ok()?;
    file.parent()?.ends_with(".proot.l2s").then_some(file)
}

/// The file that keeps the owner and mode of this one.
pub fn owner_record(path: &Path) -> PathBuf {
    let mut name = OsString::from(OWNER_RECORD);
    name.push(path.file_name().unwrap_or_default());
    name.push(".meta");
    path.with_file_name(name)
}
