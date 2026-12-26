mod pacman;
mod progress;

pub use progress::Reporter;

use super::{
    account::{self, own, Account},
    apps, desktops,
    process::{arch, is_supported, run_logged, FAKE_FILES},
};
use crate::{
    android::{
        app::{
            build::PolarBearBackend,
            event_loop::{send_event, AppUserEvent},
        },
        desktop::{
            gpu::{is_adreno, is_mali},
            settings::Settings,
            shell::theme::text_on,
            Desktop,
        },
        utils::{application_context::get_application_context, ndk::SystemFont},
    },
    core::config::{self, arch_fs_root, ARCH_FS_ARCHIVE},
};
use android_activity::AndroidApp;
use egui::Color32;
use ndk::asset::Asset;
use pacman::{cache_size, Pacman};
use progress::{megabytes, Meter};
use std::{
    cell::LazyCell,
    collections::HashSet,
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{symlink, OpenOptionsExt, PermissionsExt},
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    thread,
    time::Duration,
};
use tar::Archive;
use xz2::read::XzDecoder;

/// What the desktop needs. Everything else is for the person to install.
const PACKAGES: &[&str] = &[
    // Android's fonts are used, but Firefox wants to see one.
    "ttf-liberation",
    "sudo",
    "firefox",
    "xorg-xwayland",
    "xwayland-satellite",
    "xkeyboard-config",
    "xdg-desktop-portal",
    "xdg-desktop-portal-gtk",
    "xdg-utils",
    "pulseaudio",
    "pulseaudio-alsa",
    // They give the menus of GTK 3 apps and Firefox to the desktop.
    "appmenu-gtk-module",
    "libdbusmenu-gtk3",
];

/// Vulkan for the phone's GPU, if there is one for Linux. OpenGL comes with Mesa.
const GPU_PACKAGE: &str = "vulkan-freedreno";

/// Of the packages, the ones that don't come back when the user removes them.
const REMOVABLE: &[&str] = &[
    "firefox",
    "kate",
    "okular",
    "gwenview",
    "ark",
    "kcalc",
    "breeze",
    "konsole",
    "dolphin",
    "gnome-console",
    "gnome-text-editor",
    "mate-terminal",
    "pluma",
    "qterminal",
    "featherpad",
    "xfce4-terminal",
    "thunar",
    "mousepad",
];

/// What takes minutes to unpack for nothing: 33000 icons that are in a library too.
const NO_EXTRACT: &str = "usr/share/icons/breeze/* usr/share/icons/breeze-dark/*";

/// A copy of pacman and its libraries, there as long as an install isn't finished. pacman upgrades
/// itself and its libraries too, and if it is killed half way, the real one may not start again.
const PACMAN_COPY: &str = "opt/localdesktop-pacman";

/// The archive has a signing key that its pacman trusts, so everyone could sign packages with it.
const KNOWN_KEY: &str = "private-keys-v1.d/A3445E3CF912AF4E5B171842559258ACC03190BF.key";

/// Without internet, whatever failed because of that. The details are in the log.
const OFFLINE: &str = "Check the internet connection";

/// The slow part of the first run, shown on the setup screen.
#[derive(Clone, Copy)]
enum Step {
    Download,
    Unpack,
    Packages,
    Start,
}

impl Step {
    fn title(self) -> &'static str {
        match self {
            Step::Download => "Download Arch Linux",
            Step::Unpack => "Unpack Arch Linux",
            Step::Packages => "Install the desktop",
            Step::Start => "Start the desktop",
        }
    }

    /// Expected seconds on a typical phone, until the real sizes are known.
    fn weight(self) -> f64 {
        match self {
            Step::Download => 60.0,
            Step::Unpack => 45.0,
            Step::Packages => 480.0,
            Step::Start => 3.0,
        }
    }
}

fn rootfs_missing() -> bool {
    Path::new(arch_fs_root())
        .read_dir()
        .map_or(true, |mut d| d.next().is_none())
}

fn rootfs_archive() -> PathBuf {
    get_application_context()
        .data_dir
        .join("archlinux-fs.tar.xz")
}

fn package_records() -> PathBuf {
    Path::new(arch_fs_root()).join("var/lib/pacman/local")
}

/// The name in a record's `name-version-release`.
fn package_name(record: &str) -> Option<&str> {
    record.rsplitn(3, '-').nth(2)
}

/// The version of a package that has to be installed again (see [`mend_package_records`]).
const CUT_SHORT: &str = "0-0";

/// The installed packages, from pacman's own records: asking pacman takes a start of PRoot.
fn installed() -> HashSet<String> {
    let records = fs::read_dir(package_records()).into_iter().flatten();
    records
        .flatten()
        .filter_map(|record| record.file_name().into_string().ok())
        .filter(|record| !record.ends_with(CUT_SHORT))
        .filter_map(|record| package_name(&record).map(String::from))
        .collect()
}

/// The packages that the desktop needs and doesn't have. What the user removed isn't missing:
/// pacman wrote down that it was there.
fn missing_packages() -> Vec<&'static str> {
    let installed = installed();
    let log = LazyCell::new(|| {
        let log = fs::read(Path::new(arch_fs_root()).join("var/log/pacman.log"));
        String::from_utf8_lossy(&log.unwrap_or_default()).into_owned()
    });
    let was_removed =
        |it: &str| REMOVABLE.contains(&it) && log.contains(&format!(" installed {it} ("));
    let all = PACKAGES.iter().chain(desktops::chosen().packages).copied();
    let all = all.chain(is_adreno().then_some(GPU_PACKAGE));
    all.filter(|it| !installed.contains(*it) && !was_removed(it))
        .collect()
}

fn desktop_installed() -> bool {
    !Path::new(arch_fs_root()).join(PACMAN_COPY).exists() && missing_packages().is_empty()
}

fn download_rootfs(r: &Reporter, step: usize) -> Result<(), String> {
    let archive = rootfs_archive();
    if archive.exists() || !rootfs_missing() {
        return Ok(());
    }
    let part = archive.with_extension("xz.part");
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())?;
    r.log(format!("Downloading {ARCH_FS_ARCHIVE}"));

    let mut failures = 0;
    while let Err(error) = fetch(&client, &part, r, step) {
        failures += 1;
        if failures == 5 {
            let cause = error
                .get_ref()
                .and_then(|it| it.downcast_ref::<reqwest::Error>());
            return Err(match cause {
                Some(cause) if !cause.is_status() => OFFLINE.to_string(),
                _ => format!("Couldn't download Arch Linux: {error}"),
            });
        }
        let wait = 3 * failures;
        r.error(format!(
            "The download stopped ({error}). Resuming in {wait} s."
        ));
        thread::sleep(Duration::from_secs(wait));
    }
    fs::rename(&part, &archive).map_err(|e| format!("Couldn't save the download: {e}"))
}

/// Download what is still missing.
fn fetch(
    client: &reqwest::blocking::Client,
    part: &Path,
    r: &Reporter,
    step: usize,
) -> io::Result<()> {
    let have = fs::metadata(part).map_or(0, |it| it.len());
    let response = client
        .get(ARCH_FS_ARCHIVE)
        .header(reqwest::header::RANGE, format!("bytes={have}-"))
        .send()
        .map_err(|error| io::Error::other(error.without_url()))?;
    if response.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        // All of it is there, but the app was closed before it said so.
        return Ok(());
    }
    let response = response
        .error_for_status()
        .map_err(|error| io::Error::other(error.without_url()))?;
    let resumed = response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
    let start = if resumed { have } else { 0 };
    let total = start + response.content_length().unwrap_or(0);
    if start > 0 {
        r.log(format!(
            "Resuming at {} of {}",
            megabytes(start),
            megabytes(total)
        ));
    }
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(part)?;
    let mut meter = Meter::default();
    meter.set(start);
    let mut response = Counted {
        inner: response,
        meter,
        total,
        r,
        step,
    };
    io::copy(&mut response, &mut file).map(drop)
}

/// Shows how much of a file was read.
struct Counted<'a, R> {
    inner: R,
    meter: Meter,
    total: u64,
    r: &'a Reporter,
    step: usize,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        let (meter, total) = (&mut self.meter, self.total);
        meter.set(meter.done + n as u64);
        let fraction = meter.done as f64 / total as f64;
        self.r.update(self.step, fraction, meter.describe(total));
        Ok(n)
    }
}

fn unpack_rootfs(r: &Reporter, step: usize) -> Result<(), String> {
    if !rootfs_missing() {
        return Ok(());
    }
    let data_dir = &get_application_context().data_dir;
    let archive = rootfs_archive();
    let extracted = data_dir.join("archlinux-aarch64");
    // Left by an app that was closed here. Some of its folders are read-only.
    let _ = Command::new("chmod")
        .args(["-R", "u+w"])
        .arg(&extracted)
        .status();
    let _ = fs::remove_dir_all(&extracted);

    let file = File::open(&archive).map_err(|e| format!("Couldn't open the download: {e}"))?;
    let reader = Counted {
        total: file.metadata().map_or(0, |it| it.len()),
        inner: file,
        meter: Meter::default(),
        r,
        step,
    };
    if let Err(error) = Archive::new(XzDecoder::new(reader)).unpack(data_dir) {
        let _ = fs::remove_dir_all(&extracted);
        let _ = fs::remove_file(&archive);
        return Err(format!(
            "Couldn't unpack Arch Linux: {error}. The download was removed, so trying again starts it over."
        ));
    }
    let fs_root = Path::new(arch_fs_root());
    // Only an empty folder, which would stop the rename.
    let _ = fs::remove_dir(fs_root);
    // The home folder of a user nobody needs (see `account.rs`).
    let _ = fs::remove_dir_all(extracted.join("home/alarm"));
    // Or a phone that turns off now could keep the folder, but not what is in its files.
    rustix::fs::sync();
    fs::rename(&extracted, fs_root)
        .map_err(|e| format!("Couldn't move Arch Linux into place: {e}"))?;
    let _ = fs::remove_file(&archive);
    fake_system_files();
    Ok(())
}

/// Let pacman trust a key of its own instead of the one everyone has.
pub fn replace_known_key() {
    let keys = Path::new(arch_fs_root()).join("etc/pacman.d/gnupg");
    if keys.exists() && !keys.join(KNOWN_KEY).exists() {
        return;
    }
    let command = "cd /etc/pacman.d && rm -rf gnupg.new &&
        pacman-key --gpgdir $PWD/gnupg.new --init &&
        pacman-key --gpgdir $PWD/gnupg.new --populate &&
        rm -rf gnupg && mv gnupg.new gnupg";
    let ended = run_logged(arch(command, None), |line| log::debug!("{line}"));
    if !ended.as_ref().is_ok_and(|it| it.success()) {
        log::error!("Failed to replace the key of pacman: {ended:?}");
    }
}

fn install_packages(r: &Reporter, step: usize) -> Result<(), String> {
    replace_known_key();
    let cache = Path::new(arch_fs_root()).join("var/cache/pacman/pkg");
    let copy = Path::new(arch_fs_root()).join(PACMAN_COPY);

    const ATTEMPTS: u32 = 3;
    let mut problem = String::new();
    for attempt in 1..=ATTEMPTS {
        mend_package_records();
        let cut_short = copy.exists();
        // --ask 4 says yes to replacing pipewire-pulse, which PulseAudio can't be next to. An empty
        // package that needs it would stop that, so it goes first.
        //
        // pacman downloads into a new folder every time, and only finds what is outside of those.
        //
        // The hooks of an install that was cut short never ran: installing the packages they
        // come from again runs them.
        //
        // Older versions held PipeWire back, which breaks an upgrade.
        let command = format!(
            "exec 2>&1
            copy=/{PACMAN_COPY}
            run() {{
                stdbuf -oL $copy/ld-linux-aarch64.so.1 --library-path $copy $copy/pacman --noconfirm \"$@\"
            }}
            run -V > /dev/null 2>&1 || {{
                rm -rf $copy
                mkdir -p $copy
                cp -L /usr/bin/pacman $(ldd /usr/bin/pacman | sed -n 's/.*=> \\(.*\\) (.*/\\1/p') $copy || exit
            }}
            sed -i -E -e 's|^#NoExtract .*|NoExtract = {NO_EXTRACT}|' \
                -e '/^IgnorePkg/s/ [^ ]*(pipewire|wireplumber)[^ ]*//g' /etc/pacman.conf
            run -Rdd pulse-native-provider > /dev/null 2>&1
            cd /var/cache/pacman/pkg
            rm -f download-*/*.part
            mv download-*/* . 2> /dev/null
            run -Syu --needed --noprogressbar --overwrite '*' --ask 4 --assume-installed qt6-webengine {} || exit
            {cut_short} && run -S $(run -Qqo /usr/share/libalpm/hooks/*) > /dev/null 2>&1
            sync
            rm -rf /var/cache/pacman/pkg/* $copy",
            missing_packages().join(" ")
        );
        let pacman = Mutex::new(Pacman::default());
        let report = |pacman: &Pacman| {
            if let Some(weight) = pacman.weight() {
                r.set_weight(step, weight);
            }
            r.update(step, pacman.fraction(), pacman.detail());
        };
        let running = AtomicBool::new(true);
        let ended = thread::scope(|scope| {
            scope.spawn(|| {
                while running.load(Ordering::Relaxed) {
                    let mut pacman = pacman.lock().unwrap();
                    if pacman.is_downloading() {
                        pacman.set_cache_size(cache_size(&cache));
                        report(&pacman);
                    }
                    drop(pacman);
                    thread::sleep(Duration::from_millis(250));
                }
            });
            let ended = run_logged(arch(&command, None), |line| {
                if line.starts_with("error:") {
                    r.error(&line);
                } else {
                    r.log(&line);
                }
                let mut pacman = pacman.lock().unwrap();
                pacman.line(&line);
                report(&pacman);
            });
            running.store(false, Ordering::Relaxed);
            ended
        });

        if desktop_installed() {
            return Ok(());
        }

        let pacman = pacman.into_inner().unwrap();
        if !cut_short && !pacman.has_changed_packages() {
            // Nothing to finish.
            let _ = fs::remove_dir_all(&copy);
        }
        let reason = pacman.error.unwrap_or_else(|| match ended {
            Ok(status) if status.success() => "some packages are still missing".to_string(),
            Ok(status) => format!("pacman stopped ({status})"),
            Err(error) => error.to_string(),
        });
        problem = if pacman.is_offline {
            OFFLINE.to_string()
        } else {
            format!("Couldn't install the desktop: {reason}")
        };
        if attempt < ATTEMPTS {
            let next = attempt + 1;
            r.log(format!(
                "Trying again in 5 s (attempt {next} of {ATTEMPTS})"
            ));
            thread::sleep(Duration::from_secs(5));
        }
    }
    Err(problem)
}

/// Clean up after a pacman that was killed, such as by closing the app. Nothing runs in the guest
/// yet.
fn mend_package_records() {
    let lock = Path::new(arch_fs_root()).join("var/lib/pacman/db.lck");
    if !lock.exists() {
        return;
    }
    let mut finished = Vec::new();
    for record in fs::read_dir(package_records())
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = record.path();
        // PRoot's owner records are in there too.
        if !path.is_dir() {
            continue;
        }
        // pacman writes this one last.
        if let Ok(files) = fs::metadata(path.join("files")) {
            finished.push((files.modified().ok(), path.join("files")));
            continue;
        }
        // It would take the version it was installing for done, but it upgrades version 0.
        if let Some(name) = record.file_name().to_str().and_then(package_name) {
            let mended = path.with_file_name(format!("{name}-{CUT_SHORT}"));
            let desc = format!("%NAME%\n{name}\n\n%VERSION%\n{CUT_SHORT}\n\n");
            let _ = fs::rename(&path, &mended);
            let _ = fs::write(mended.join("desc"), desc);
            let _ = File::create(mended.join("files"));
        }
    }

    // When files move to another package, the older package still lists them until its own upgrade,
    // which deletes them unless it is part of the same run. So only the newest owner keeps them.
    finished.sort_by(|a, b| b.cmp(a));
    let mut owned = HashSet::new();
    for (_, path) in finished {
        let list = fs::read_to_string(&path).unwrap_or_default();
        let mine = |line: &&str| {
            let is_file = !(line.is_empty()
                || line.starts_with('%')
                || line.ends_with('/')
                || line.contains('\t'));
            !is_file || owned.insert(line.to_string())
        };
        let kept: String = list
            .lines()
            .filter(mine)
            .flat_map(|line| [line, "\n"])
            .collect();
        if kept != list {
            let _ = fs::write(&path, kept);
        }
    }
    let _ = fs::remove_file(lock);
}

/// Put the offline User Manual for this app version into the user's Documents. Best effort: a
/// failed download is not worth a retry.
fn download_user_manual() {
    let Some(account) = account::current() else {
        return;
    };
    let folder = account.home_dir().join("Documents");
    let _ = fs::create_dir_all(&folder);
    let response = reqwest::blocking::get(config::user_manual_url());
    if let Ok(bytes) = response.and_then(|it| it.error_for_status()?.bytes()) {
        // No version in the name, so that an update replaces it.
        let _ = fs::write(folder.join("Local Desktop - User Manual.pdf"), bytes);
    }
}

/// Write a file of the guest, unless it already says that.
pub fn write_file(path: &str, content: impl AsRef<[u8]>, mode: u32) {
    let path = Path::new(arch_fs_root()).join(path);
    if fs::read(&path).is_ok_and(|current| current == content.as_ref()) {
        return;
    }
    let write = || -> io::Result<()> {
        fs::create_dir_all(path.parent().unwrap_or(Path::new("/")))?;
        // On a full disk the old one stays.
        let new = path.with_extension("new");
        let _ = fs::remove_file(&new);
        let mut options = OpenOptions::new();
        let mut file = options.write(true).create_new(true).mode(mode).open(&new)?;
        file.write_all(content.as_ref())?;
        own(&path, mode, 0)?;
        fs::rename(new, &path)
    };
    if let Err(error) = write() {
        log::warn!("Failed to write {}: {error}", path.display());
    }
}

/// proot binds these over the real /proc and /sys files Android hides from apps.
fn fake_system_files() {
    let fs_root = Path::new(arch_fs_root());
    // The rootfs tarball ships proc/ and sys/ as 0555. root/ may have become the user's home.
    for dir in ["proc", "sys", "sys/.empty", "root"] {
        let _ = fs::create_dir_all(fs_root.join(dir));
        let _ = fs::set_permissions(fs_root.join(dir), fs::Permissions::from_mode(0o700));
    }

    for (fake, _, content) in FAKE_FILES {
        let path = fs_root.join(fake);
        if let Err(error) = fs::write(&path, content) {
            log::warn!("Failed to write {}: {error}", path.display());
        }
    }
}

fn setup_machine_id() {
    let fs_root = Path::new(arch_fs_root());
    let current = fs::read_to_string(fs_root.join("etc/machine-id")).unwrap_or_default();
    if current.trim().len() != 32 {
        match fs::read_to_string("/proc/sys/kernel/random/uuid") {
            Ok(uuid) => write_file("etc/machine-id", uuid.replace('-', ""), 0o444),
            Err(error) => log::warn!("No machine-id: {error}"),
        }
    }
    let _ = fs::create_dir_all(fs_root.join("var/lib/dbus"));
    let _ = symlink("/etc/machine-id", fs_root.join("var/lib/dbus/machine-id"));
}

pub(super) fn open_asset(android_app: &AndroidApp, name: &str) -> Option<Asset> {
    android_app.asset_manager().open(&CString::new(name).ok()?)
}

/// Let the user do things as root, with the password. By name too: a user made by hand in an older
/// version may not be in the group.
fn setup_sudo(account: &Account) {
    write_file(
        "etc/sudoers.d/localdesktop",
        format!("%wheel, {} ALL=(ALL:ALL) ALL\n", account.name),
        0o440,
    );
}

/// What every shell and app of the desktop's user needs to find the desktop.
fn setup_session(account: &Account) {
    let Account { name, uid, .. } = account;
    // Empty at every start, as on a real Linux.
    let runtime = Path::new(arch_fs_root()).join(format!("run/user/{uid}"));
    let _ = fs::remove_dir_all(&runtime);
    if let Err(error) = fs::create_dir_all(&runtime).and_then(|_| own(&runtime, 0o700, *uid)) {
        log::warn!("Failed to create {}: {error}", runtime.display());
    }
    write_file(
        "etc/profile.d/localdesktop.sh",
        format!(
            "# Written by Local Desktop
if [ \"$USER\" = {name} ]; then
    export XDG_RUNTIME_DIR=/run/user/{uid}
    export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/{uid}/bus
    export {}
    export PULSE_SERVER=unix:/tmp/pulse/native
    # Android has no user namespaces for their sandboxes.
    export ELECTRON_DISABLE_SANDBOX=1
    export WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1
    export FLATPAK_BWRAP=bwrap
    export _JAVA_AWT_WM_NONREPARENTING=1
    # It looks for them where Android sees it.
    export VLC_PLUGIN_PATH=/usr/lib/vlc/plugins
    export GTK_MODULES=appmenu-gtk-module
    # It tells its menus only by the numbers of X11 windows.
    export ELECTRON_FORCE_WINDOW_MENU_BAR=1
fi
",
            desktops::chosen().environment
        ),
        0o644,
    );
    let mali_profile = Path::new(arch_fs_root()).join("etc/profile.d/zz-localdesktop-mali.sh");
    if is_mali() {
        write_file(
            "etc/profile.d/zz-localdesktop-mali.sh",
            include_str!("../../../patches/build-panvk/panvk-zerocopy.env"),
            0o644,
        );
    } else {
        let _ = fs::remove_file(mali_profile);
    }
}

/// Let Linux use the fonts of Android, which has them for nearly every script.
fn setup_fonts() {
    let family = SystemFont::find(c"sans-serif", 400, "").family();
    write_file(
        "etc/fonts/conf.d/10-localdesktop.conf",
        format!(
            "<fontconfig>
  <dir>/system/fonts</dir>
  <alias>
    <family>sans-serif</family>
    <prefer><family>{family}</family></prefer>
  </alias>
</fontconfig>
"
        ),
        0o644,
    );
}

fn setup_app_services() {
    // Dialogs that apps ask for, such as to open a file.
    write_file(
        "usr/share/xdg-desktop-portal/localdesktop-portals.conf",
        "[preferred]\ndefault=gtk\n",
        0o644,
    );
    // KDE's apps would start one, and ask for another password.
    write_file("etc/xdg/kwalletrc", "[Wallet]\nEnabled=false\n", 0o644);
    // Kate hides its menus, and then the desktop doesn't get them either.
    write_file("etc/xdg/katerc", "[MainWindow]\nMenuBar=Enabled\n", 0o644);
}

fn setup_firefox_config() {
    write_file(
        "usr/lib/firefox/defaults/pref/autoconfig.js",
        r#"pref("general.config.filename", "localdesktop.cfg");
pref("general.config.obscure_value", 0);
pref("general.config.sandbox_enabled", false);
"#,
        0o644,
    );
    // It is required that the first line of this file is a comment, even if you have nothing to comment. Docs: https://support.mozilla.org/en-US/kb/customizing-firefox-using-autoconfig
    write_file(
        "usr/lib/firefox/localdesktop.cfg",
        r#"// Auto updated by Local Desktop on each startup, do not edit manually
defaultPref("media.cubeb.sandbox", false);
defaultPref("security.sandbox.content.level", 0);
defaultPref("media.allow-audio-non-utility", true);
defaultPref("media.rdd-process.enabled", false);
defaultPref("widget.gtk.global-menu.enabled", true);
defaultPref("widget.gtk.global-menu.wayland.enabled", true);
defaultPref("browser.aboutwelcome.enabled", false);
defaultPref("datareporting.policy.dataSubmissionEnabled", false);

try {
  var { SandboxUtils } = ChromeUtils.importESModule("resource://gre/modules/SandboxUtils.sys.mjs");
  SandboxUtils.maybeWarnAboutDisabledContentSandbox = () => {};
  SandboxUtils.observeContentSandboxPref = () => {};
} catch (_) {}
"#,
        0o644,
    );
}

/// Stand-ins for programs that want a sandbox. It needs user namespaces, which Android blocks.
fn setup_sandbox_stand_ins() {
    // For the image loaders of GTK (glycin), which start in one.
    write_file(
        "usr/local/bin/bwrap",
        r#"#!/bin/bash -e
# bwrap without the sandbox: only the options about the program itself have a meaning.
while [ $# -gt 0 ]; do
    case $1 in
        --args) mapfile -d '' -t more <&$2; shift 2; set -- "${more[@]}" "$@" ;;
        --chdir) cd "$2" || true; shift 2 ;;
        --clearenv) path=$PATH; unset $(compgen -e); PATH=$path; shift ;;
        --setenv) export "$2=$3"; shift 3 ;;
        --unsetenv) unset "$2"; shift 2 ;;
        --) shift; break ;;
        # The others by how many values they have.
        --unshare-*|--share-net|--*disable*|--as-pid-1|--die-with-parent|--new-session|\
        --level-prefix|--not-a-security-boundary) shift ;;
        --*bind*|--file|--symlink|--chmod) shift 3 ;;
        --overlay) shift 4 ;;
        --*) shift 2 ;;
        *) break ;;
    esac
done
# It may start this again.
export PATH
exec "$@"
"#,
        0o755,
    );
    for program in ["chromium", "chatgpt"] {
        write_file(
            &format!("usr/local/bin/{program}"),
            format!(
                "#!/bin/sh
[ -x /usr/bin/{program} ] || {{ echo '{program} is not installed' >&2; exit 127; }}
exec /usr/bin/{program} --no-sandbox ${{WAYLAND_DISPLAY:+--ozone-platform=wayland}} \"$@\"
"
            ),
            0o755,
        );
    }
}

/// VLC 3.x's embedded Qt video widget hands out an X11 window ID when `DISPLAY` is set, forcing
/// `egl_x11` onto `xwayland-satellite` (which lacks DRI3 on Mali, causing a black screen).
/// Wrap `/usr/bin/vlc` with `MESA_VK_WSI_DEBUG=sw` + `gles2` and override `vlc.desktop` so dock
/// and file-manager launches get GPU-accelerated YUV->RGB + scaling automatically.
fn setup_mali_vlc(account: &Account) {
    const MARKER: &str = "# Written by Local Desktop (Mali VLC fix)";
    let fs_root = Path::new(arch_fs_root());
    let wrapper = fs_root.join("usr/local/bin/vlc");
    let user_apps = account.home_dir().join(".local/share/applications");
    let user_desktop = user_apps.join("vlc.desktop");

    if !is_mali() {
        if fs::read_to_string(&wrapper).is_ok_and(|s| s.contains(MARKER)) {
            let _ = fs::remove_file(&wrapper);
        }
        if fs::read_to_string(&user_desktop).is_ok_and(|s| s.contains(MARKER)) {
            let _ = fs::remove_file(&user_desktop);
        }
        return;
    }

    write_file(
        "usr/local/bin/vlc",
        format!(
            "#!/bin/sh
{MARKER}
[ -x /usr/bin/vlc ] || {{ echo 'vlc is not installed' >&2; exit 127; }}
export MESA_VK_WSI_DEBUG=sw
exec /usr/bin/vlc --vout=gles2 --avcodec-hw=none \"$@\"
"
        ),
        0o755,
    );

    let system_desktop = fs_root.join("usr/share/applications/vlc.desktop");
    if let Ok(content) = fs::read_to_string(&system_desktop) {
        let patched = format!(
            "{MARKER}\n{}",
            content.replace("/usr/bin/vlc", "/usr/local/bin/vlc")
        );
        if fs::read_to_string(&user_desktop).ok().as_deref() != Some(patched.as_str()) {
            let _ = fs::create_dir_all(&user_apps);
            let _ = own(&user_apps, 0o755, account.uid);
            if let Err(error) = fs::write(&user_desktop, &patched) {
                log::warn!("Failed to write {}: {error}", user_desktop.display());
            } else {
                let _ = own(&user_desktop, 0o644, account.uid);
            }
        }
    }
}

/// Deploy the self-contained Mali GPU installer (`install-mali-gpu`) into the guest, along with
/// a launcher entry (`Install Mali GPU`) and `~/Desktop/install-mali-gpu.sh`, using the scripts and
/// patches bundled into the APK (no git clone required).
fn setup_mali_installer(account: &Account) {
    const MARKER: &str = "# Written by Local Desktop (Mali GPU installer)";
    let fs_root = Path::new(arch_fs_root());
    let share_dir = fs_root.join("usr/local/share/localdesktop-panvk");
    let bin = fs_root.join("usr/local/bin/install-mali-gpu");
    let desktop_entry = fs_root.join("usr/local/share/applications/localdesktop-mali-gpu.desktop");
    let user_desktop_dir = account.home_dir().join("Desktop");
    let user_script = user_desktop_dir.join("install-mali-gpu.sh");

    if !is_mali() {
        let _ = fs::remove_dir_all(&share_dir);
        let _ = fs::remove_file(&bin);
        let _ = fs::remove_file(&desktop_entry);
        if fs::read_to_string(&user_script).is_ok_and(|s| s.contains(MARKER)) {
            let _ = fs::remove_file(&user_script);
        }
        return;
    }

    write_file(
        "usr/local/share/localdesktop-panvk/build-mesa-panvk.sh",
        include_str!("../../../patches/build-panvk/build-mesa-panvk.sh"),
        0o755,
    );
    for (name, content) in [
        (
            "01-panvk-kbase-uio-shared-pages.patch",
            include_str!("../../../patches/build-panvk/patches/01-panvk-kbase-uio-shared-pages.patch"),
        ),
        (
            "02-egl-wayland-zink-kopper-without-render-node.patch",
            include_str!("../../../patches/build-panvk/patches/02-egl-wayland-zink-kopper-without-render-node.patch"),
        ),
        (
            "03-wsi-kbase-dmabuf-present-sync.patch",
            include_str!("../../../patches/build-panvk/patches/03-wsi-kbase-dmabuf-present-sync.patch"),
        ),
        (
            "04-kraid-bindgen-fwrite-fix.patch",
            include_str!("../../../patches/build-panvk/patches/04-kraid-bindgen-fwrite-fix.patch"),
        ),
    ] {
        write_file(
            &format!("usr/local/share/localdesktop-panvk/patches/{name}"),
            content,
            0o644,
        );
    }

    write_file(
        "usr/local/bin/install-mali-gpu",
        include_str!("../../../patches/build-panvk/install-mali-gpu.sh"),
        0o755,
    );

    write_file(
        "usr/local/share/applications/localdesktop-mali-gpu.desktop",
        "[Desktop Entry]
Type=Application
Name=Install Mali GPU
Comment=Build and install patched Mesa 27 PanVK + Zink for Mali GPU acceleration
Exec=/usr/local/bin/install-mali-gpu
Icon=terminal
Terminal=true
Categories=System;Settings;
Keywords=mali;gpu;mesa;panvk;zink;vulkan;
",
        0o644,
    );

    let desktop_wrapper = format!(
        "#!/usr/bin/env bash
{MARKER}
exec /usr/local/bin/install-mali-gpu \"$@\"
"
    );
    if fs::read_to_string(&user_script).ok().as_deref() != Some(desktop_wrapper.as_str()) {
        let _ = fs::create_dir_all(&user_desktop_dir);
        let _ = own(&user_desktop_dir, 0o755, account.uid);
        if let Err(error) = fs::write(&user_script, &desktop_wrapper) {
            log::warn!("Failed to write {}: {error}", user_script.display());
        } else {
            let _ = fs::set_permissions(&user_script, fs::Permissions::from_mode(0o755));
            let _ = own(&user_script, 0o755, account.uid);
        }
    }
}

/// Files of older versions that would show up as broken apps or start programs that are gone.
fn remove_leftovers(account: &Account) {
    let fs_root = Path::new(arch_fs_root());
    for file in [
        "usr/local/share/applications/localdesktop-keyboard.desktop",
        "usr/local/bin/onboard",
        "usr/local/bin/startxfce4-localdesktop",
        "usr/local/bin/localdesktop-clipboard",
        "usr/local/bin/localdesktop-keyboard",
        "usr/local/bin/localdesktop-keyboard-relay",
        "usr/local/bin/localdesktop-no-sandbox-entries",
        "usr/local/bin/localdesktop-wlroots-output",
        "usr/local/bin/localdesktop-xfce-session-init",
        "usr/lib/libGLX_localdesktop.so.0",
    ] {
        let _ = fs::remove_file(fs_root.join(file));
    }
    // GPU drivers.
    let _ = fs::remove_dir_all(fs_root.join("opt/localdesktop-mesa"));
    let home = account.home_dir();
    for file in [
        "Desktop/localdesktop-online-docs.desktop",
        ".config/autostart/localdesktop-squeekboard.desktop",
        ".config/autostart/xfce4-power-manager.desktop",
    ] {
        let _ = fs::remove_file(home.join(file));
    }
    // Older versions wrote these settings of Xfce at every start, with a size that is wrong now.
    let old_start = home.join(".config/autostart/localdesktop-xfce-session-init.desktop");
    if fs::remove_file(old_start).is_ok() {
        let settings = ".config/xfce4/xfconf/xfce-perchannel-xml/xsettings.xml";
        let _ = fs::remove_file(home.join(settings));
    }
    // Copies of app entries with --no-sandbox added, which outlive the apps.
    let entries = fs::read_dir(home.join(".local/share/applications"));
    for entry in entries.into_iter().flatten().flatten() {
        if fs::read_to_string(entry.path()).is_ok_and(|it| it.contains("X-LocalDesktop-NoSandbox"))
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

pub fn setup(android_app: AndroidApp) -> PolarBearBackend {
    let mut steps = Vec::new();
    let needs_rootfs = rootfs_missing();
    if needs_rootfs {
        if !is_supported(&android_app) {
            return PolarBearBackend::WebView("unsupported.html".into());
        }
        steps.extend([Step::Download, Step::Unpack]);
    } else {
        fake_system_files();
    }
    let account = account::current();
    let has_home = account.as_ref().is_some_and(|it| it.home_dir().exists());
    if has_home && desktop_installed() {
        apply_fixes();
        return PolarBearBackend::Desktop(Desktop::new(android_app));
    }
    steps.extend([Step::Packages, Step::Start]);

    let titles: Vec<_> = steps.iter().map(|s| (s.title(), s.weight())).collect();
    let log = get_application_context().data_dir.join("setup.log");
    let reporter = Reporter::create(
        android_app,
        &titles,
        desktops::choice(),
        account.is_none(),
        &log,
    );
    if needs_rootfs && rootfs_archive().exists() {
        reporter.set_weight(0, 0.0);
    }
    thread::spawn(move || run_setup(reporter, steps));

    let accent = Settings::load().accent().1;
    let [accent, on_accent] =
        [accent, text_on(accent)].map(|color: Color32| color.to_hex()[1..].to_string());
    PolarBearBackend::WebView(format!(
        "setup-progress.html?accent={accent}&on-accent={on_accent}"
    ))
}

fn run_setup(reporter: &Reporter, steps: Vec<Step>) {
    loop {
        let result = panic::catch_unwind(AssertUnwindSafe(|| run_steps(reporter, &steps)));
        let result = result.unwrap_or_else(|panic| {
            Err(panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "Unknown error".to_string()))
        });
        match result {
            Ok(()) => {
                reporter.finish();
                reporter.log("All set, starting the desktop");
                thread::sleep(Duration::from_millis(1200));
                send_event(AppUserEvent::SetupFinished);
                return;
            }
            Err(error) => {
                reporter.fail(error);
                reporter.wait_for_retry();
                reporter.log("Trying again");
            }
        }
    }
}

fn run_steps(r: &Reporter, steps: &[Step]) -> Result<(), String> {
    for (i, step) in steps.iter().enumerate() {
        r.start(i);
        match step {
            Step::Download => download_rootfs(r, i)?,
            Step::Unpack => unpack_rootfs(r, i)?,
            Step::Packages => loop {
                // Only between two runs of pacman, which writes the same files.
                let has_account = take_answers(r)?;
                if !desktop_installed() {
                    r.start(i);
                    install_packages(r, i)?;
                } else if has_account {
                    break;
                } else {
                    r.done(i);
                    r.wait_for_answer();
                }
            },
            Step::Start => {
                r.update(i, 0.5, "Applying the Local Desktop settings");
                apply_fixes();
                thread::spawn(download_user_manual);
            }
        }
        r.done(i);
    }
    Ok(())
}

/// Do what the user asked for so far. Returns whether there is an account.
fn take_answers(r: &Reporter) -> Result<bool, String> {
    if let Some(desktop) = r.desktop() {
        desktops::choose(desktop.id).map_err(|e| format!("Couldn't save the choice: {e}"))?;
    }
    let account = match account::current() {
        Some(account) => account,
        None => {
            let Some(picks) = r.apps() else {
                return Ok(false);
            };
            let Some((name, password)) = r.take_account() else {
                return Ok(false);
            };
            // First, because nothing is asked anymore once there is an account.
            apps::pick(&picks).map_err(|e| format!("Couldn't save the choice: {e}"))?;
            match account::create(&name, &password) {
                Ok(account) => account,
                Err(problem) => {
                    r.refuse_account(problem);
                    return Ok(false);
                }
            }
        }
    };
    account::move_in(&account).map_err(|e| format!("Couldn't make {}: {e}", account.home))?;
    Ok(true)
}

/// Android's time zone.
fn setup_time_zone() {
    let mut zone = [0; libc::PROP_VALUE_MAX as usize];
    let name = c"persist.sys.timezone".as_ptr();
    let length = unsafe { libc::__system_property_get(name, zone.as_mut_ptr().cast()) };
    let zone = String::from_utf8_lossy(&zone[..length.max(0) as usize]);
    let link = Path::new(arch_fs_root()).join("etc/localtime");
    let _ = fs::remove_file(&link);
    let _ = symlink(format!("/usr/share/zoneinfo/{zone}"), link);
}

/// Settings and fixes that run on every start, after the slow steps, so updates reach old installs.
fn apply_fixes() {
    let Some(account) = account::current() else {
        return;
    };
    mend_package_records();
    // Installing packages left them unreadable for the user, up to version 3.3.0.
    for file in ["etc/passwd", "etc/group"] {
        let _ = own(&Path::new(arch_fs_root()).join(file), 0o644, 0);
    }
    setup_machine_id();
    setup_time_zone();
    setup_sudo(&account);
    setup_firefox_config();
    setup_sandbox_stand_ins();
    setup_fonts();
    setup_app_services();
    setup_session(&account);
    setup_mali_vlc(&account);
    setup_mali_installer(&account);
    remove_leftovers(&account);
}
