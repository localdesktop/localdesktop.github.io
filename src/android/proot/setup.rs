mod pacman;
mod progress;

pub use progress::Reporter;

use super::process::ArchProcess;
use crate::{
    android::{
        accessibility::AppUserEvent,
        app::build::PolarBearBackend,
        backend::{
            wayland::{Compositor, TouchMode, WaylandBackend},
            webview::WebviewBackend,
        },
        utils::application_context::get_application_context,
        utils::ndk::{
            density_dpi, long_press_timeout_ms, refresh_rate_millihz, scale_factor, touch_slop_px,
        },
    },
    core::config::{
        self, arch_fs_root, CommandConfig, ARCH_FS_ARCHIVE, DOCS_HOME_URL,
        PIPEWIRE_GUEST_RUNTIME_DIR, PULSE_GUEST_SERVER,
    },
};
use pacman::{cache_size, Pacman};
use pathdiff::diff_paths;
use progress::{megabytes, Meter};
use smithay::utils::Clock;
use std::{
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{BufReader, ErrorKind, Read, Write},
    os::unix::fs::{symlink, PermissionsExt},
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
    process,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tar::Archive;
use winit::event_loop::EventLoopProxy;
use winit::platform::android::activity::AndroidApp;
use xz2::read::XzDecoder;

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
            Step::Packages => 360.0,
            Step::Start => 3.0,
        }
    }
}

/// Settings and fixes that run on every start, after the slow steps, so updates reach old installs.
const FIXES: &[fn(&AndroidApp)] = &[
    simulate_linux_sysdata,
    setup_machine_id,
    setup_pipewire_package_lock,
    setup_account_files,
    setup_firefox_config,
    setup_fake_bwrap,
    setup_chromium_no_sandbox,
    setup_onboard_signal_fix,
    setup_guest_mesa,
    setup_xfce_wayland,
    fix_xkb_symlink,
];

const GUEST_MESA_ASSET: &str = "guest-mesa.tar.xz";

/// Older versions held these back with `IgnorePkg`. That turned every `pacman -Syu` into a
/// partial upgrade, which fails as soon as Arch updates a library they depend on, so the
/// hold is now removed on every start.
const PIPEWIRE_LEGACY_LOCK_PACKAGES: &[&str] = &[
    "libpipewire",
    "pipewire",
    "pipewire-alsa",
    "pipewire-audio",
    "pipewire-jack",
    "pipewire-pulse",
    "pipewire-v4l2",
    "pipewire-zeroconf",
    "gst-plugin-pipewire",
    "wireplumber",
];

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

fn desktop_installed() -> bool {
    ArchProcess {
        command: get_application_context().local_config.command.check,
        user: None,
        log: None,
    }
    .run()
    .status
    .success()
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
            return Err(format!(
                "Couldn't download Arch Linux: {error}. Check the internet connection, then try again."
            ));
        }
        let wait = 3 * failures;
        r.error(format!("The download stopped ({error}). Resuming in {wait} s."));
        thread::sleep(Duration::from_secs(wait));
    }
    fs::rename(&part, &archive).map_err(|e| format!("Couldn't save the download: {e}"))
}

fn fetch(
    client: &reqwest::blocking::Client,
    part: &Path,
    r: &Reporter,
    step: usize,
) -> Result<(), String> {
    let have = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    let mut request = client.get(ARCH_FS_ARCHIVE);
    if have > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let mut response = request
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.without_url().to_string())?;
    let resumed = response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
    let start = if resumed { have } else { 0 };
    let total = start + response.content_length().unwrap_or(0);
    if resumed {
        r.log(format!("Resuming at {} of {}", megabytes(have), megabytes(total)));
    }

    let mut options = OpenOptions::new();
    options.create(true);
    if resumed {
        options.append(true);
    } else {
        options.write(true).truncate(true);
    }
    let mut file = options
        .open(part)
        .map_err(|e| format!("Couldn't save the download: {e}"))?;

    let mut meter = Meter::new(start);
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let n = response.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        file.write_all(&buffer[..n])
            .map_err(|e| format!("Couldn't save the download: {e}"))?;
        meter.set(meter.done + n as u64);
        if total > 0 {
            r.update(step, meter.done as f64 / total as f64, meter.describe(total));
        }
    }
    if total > 0 && meter.done < total {
        return Err("the connection closed early".to_string());
    }
    Ok(())
}

/// Counts the compressed bytes read, which tells how far the unpacking is.
struct Counted<R> {
    inner: R,
    read: Arc<AtomicU64>,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

fn unpack_rootfs(r: &Reporter, step: usize) -> Result<(), String> {
    if !rootfs_missing() {
        return Ok(());
    }
    let data_dir = get_application_context().data_dir;
    let archive = rootfs_archive();
    let extracted = data_dir.join("archlinux-aarch64");
    let _ = fs::remove_dir_all(&extracted);

    let file = File::open(&archive).map_err(|e| format!("Couldn't open the download: {e}"))?;
    let size = file.metadata().map(|m| m.len()).unwrap_or(0).max(1);
    let read = Arc::new(AtomicU64::new(0));
    let unpacking = Arc::new(AtomicBool::new(true));
    let ticker = {
        let (r, read, unpacking) = (r.clone(), read.clone(), unpacking.clone());
        thread::spawn(move || {
            while unpacking.load(Ordering::Relaxed) {
                let fraction = read.load(Ordering::Relaxed) as f64 / size as f64;
                r.update(
                    step,
                    fraction,
                    format!("Writing files into the app's storage, {:.0}%", fraction * 100.0),
                );
                thread::sleep(Duration::from_millis(200));
            }
        })
    };
    let reader = Counted {
        inner: BufReader::new(file),
        read,
    };
    let result = Archive::new(XzDecoder::new(reader)).unpack(&data_dir);
    unpacking.store(false, Ordering::Relaxed);
    let _ = ticker.join();

    if let Err(error) = result {
        let _ = fs::remove_dir_all(&extracted);
        let _ = fs::remove_file(&archive);
        return Err(format!(
            "Couldn't unpack Arch Linux: {error}. The download was removed, so trying again starts it over."
        ));
    }
    let fs_root = Path::new(arch_fs_root());
    // Only an empty folder, which would stop the rename.
    let _ = fs::remove_dir(fs_root);
    fs::rename(&extracted, fs_root)
        .map_err(|e| format!("Couldn't move Arch Linux into place: {e}"))?;
    let _ = fs::remove_file(&archive);
    Ok(())
}

struct Follow {
    pacman: Pacman,
    meter: Option<(u64, Meter)>,
    weighed: bool,
    last_error: Option<String>,
}

impl Follow {
    fn report(&mut self, r: &Reporter, step: usize) {
        if !self.weighed {
            if let Some(weight) = self.pacman.weight() {
                r.set_weight(step, weight);
                self.weighed = true;
            }
        }
        let (downloaded, speed) = self
            .meter
            .as_ref()
            .map_or((0, 0.0), |(_, m)| (m.done, m.speed()));
        r.update(
            step,
            self.pacman.fraction(downloaded),
            self.pacman.detail(downloaded, speed),
        );
    }
}

fn install_packages(r: &Reporter, step: usize) -> Result<(), String> {
    simulate_linux_sysdata_files();
    if desktop_installed() {
        return Ok(());
    }
    let CommandConfig { install, .. } = get_application_context().local_config.command;
    release_pipewire_package_lock();
    let fs_root = PathBuf::from(arch_fs_root());
    let cache = fs_root.join("var/cache/pacman/pkg");

    const ATTEMPTS: u32 = 3;
    let mut problem = String::new();
    for attempt in 1..=ATTEMPTS {
        let _ = fs::remove_file(fs_root.join("var/lib/pacman/db.lck"));
        let follow = Arc::new(Mutex::new(Follow {
            pacman: Pacman::default(),
            meter: None,
            weighed: false,
            last_error: None,
        }));

        let running = Arc::new(AtomicBool::new(true));
        let ticker = {
            let (r, follow, running, cache) =
                (r.clone(), follow.clone(), running.clone(), cache.clone());
            thread::spawn(move || {
                while running.load(Ordering::Relaxed) {
                    let mut f = follow.lock().unwrap();
                    if f.pacman.downloading() {
                        let size = cache_size(&cache);
                        let (start, meter) =
                            f.meter.get_or_insert_with(|| (size, Meter::new(0)));
                        let done = size.saturating_sub(*start);
                        meter.set(done);
                        f.report(&r, step);
                    }
                    drop(f);
                    thread::sleep(Duration::from_millis(250));
                }
            })
        };

        let output = {
            let (r, follow) = (r.clone(), follow.clone());
            ArchProcess {
                command: format!("exec 2>&1; {install}"),
                user: None,
                log: Some(Arc::new(move |line: String| {
                    let mut f = follow.lock().unwrap();
                    if line.starts_with("error:") {
                        r.error(&line);
                        f.last_error = Some(line.clone());
                    } else {
                        r.log(&line);
                    }
                    f.pacman.line(&line);
                    f.report(&r, step);
                })),
            }
            .run()
        };
        running.store(false, Ordering::Relaxed);
        let _ = ticker.join();

        if desktop_installed() {
            thread::spawn(download_user_manual);
            return Ok(());
        }

        let last_error = follow.lock().unwrap().last_error.take();
        problem = match last_error {
            Some(error) => error,
            None if output.status.success() => {
                "pacman finished, but some desktop packages are still missing".to_string()
            }
            None => format!("pacman stopped ({})", output.status),
        };
        if attempt < ATTEMPTS {
            r.error(format!(
                "{problem}. Trying again in 5 s (attempt {} of {ATTEMPTS}).",
                attempt + 1
            ));
            thread::sleep(Duration::from_secs(5));
        }
    }
    Err(format!("Couldn't install the desktop: {problem}"))
}

fn simulate_linux_sysdata(_: &AndroidApp) {
    simulate_linux_sysdata_files();
}

/// proot binds these over the real /proc and /sys files Android hides from apps.
fn simulate_linux_sysdata_files() {
    let fs_root = Path::new(arch_fs_root());
    if !fs_root.is_dir() {
        return;
    }

    // The rootfs tarball ships proc/ and sys/ as 0555.
    for dir in ["proc", "sys"] {
        let _ = fs::create_dir_all(fs_root.join(dir));
        let _ = fs::set_permissions(fs_root.join(dir), fs::Permissions::from_mode(0o700));
    }
    let selinux_empty = fs_root.join("sys/.empty");
    if !selinux_empty.exists() {
        let _ = fs::create_dir(&selinux_empty);
        let _ = fs::set_permissions(&selinux_empty, fs::Permissions::from_mode(0o700));
    }

    // Android denies reading /proc/bus/pci/devices, and libpci exits on that inside Firefox's
    // GPU probe, which then turns off hardware rendering and WebGL. An empty list lets it go on.
    let proc_files = [
        ("proc/.loadavg", "0.12 0.07 0.02 2/165 765\n"),
        ("proc/.stat", "cpu  1957 0 2877 93280 262 342 254 87 0 0\ncpu0 31 0 226 12027 82 10 4 9 0 0\n"),
        ("proc/.uptime", "124.08 932.80\n"),
        ("proc/.version", "Linux version 6.2.1 (proot@termux) (gcc (GCC) 12.2.1 20230201, GNU ld (GNU Binutils) 2.40) #1 SMP PREEMPT_DYNAMIC Wed, 01 Mar 2023 00:00:00 +0000\n"),
        ("proc/.vmstat", "nr_free_pages 1743136\nnr_zone_inactive_anon 179281\nnr_zone_active_anon 7183\n"),
        ("proc/.sysctl_entry_cap_last_cap", "40\n"),
        ("proc/.sysctl_inotify_max_user_watches", "4096\n"),
        ("proc/.pci_devices", ""),
    ];
    for (path, content) in proc_files {
        let path = fs_root.join(path);
        if !path.exists() {
            if let Err(error) = fs::write(&path, content) {
                log::warn!("Failed to write {}: {error}", path.display());
            }
        }
    }
}

fn setup_machine_id(_: &AndroidApp) {
    let fs_root = Path::new(arch_fs_root());
    let machine_id = fs_root.join("etc/machine-id");

    let existing = fs::read_to_string(&machine_id).unwrap_or_default();
    if !is_valid_machine_id(&existing) {
        if let Some(parent) = machine_id.parent() {
            fs::create_dir_all(parent).expect("Failed to create /etc for machine-id");
        }

        let _ = fs::set_permissions(&machine_id, fs::Permissions::from_mode(0o644));
        fs::write(&machine_id, format!("{}\n", generate_machine_id()))
            .expect("Failed to write machine-id");
        let _ = fs::set_permissions(&machine_id, fs::Permissions::from_mode(0o444));
        log::info!("Seeded guest /etc/machine-id");
    }

    let dbus_dir = fs_root.join("var/lib/dbus");
    fs::create_dir_all(&dbus_dir).expect("Failed to create /var/lib/dbus");
    let dbus_machine_id = dbus_dir.join("machine-id");
    match fs::symlink_metadata(&dbus_machine_id) {
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {
            symlink("/etc/machine-id", &dbus_machine_id)
                .expect("Failed to symlink /var/lib/dbus/machine-id");
        }
        Err(err) => panic!("Failed to inspect /var/lib/dbus/machine-id: {}", err),
    }
}

fn is_valid_machine_id(value: &str) -> bool {
    let value = value.trim();
    value.len() == 32
        && value.chars().all(|c| c.is_ascii_hexdigit())
        && value.chars().any(|c| c != '0')
}

fn generate_machine_id() -> String {
    if let Ok(uuid) = fs::read_to_string("/proc/sys/kernel/random/uuid") {
        let id = uuid.trim().replace('-', "").to_ascii_lowercase();
        if is_valid_machine_id(&id) {
            return id;
        }
    }

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    format!("{:016x}{:016x}", nanos as u64, process::id() as u64)
}

/// Drop the offline User Manual for this app version onto the guest desktop.
///
/// The filename carries no version so an update overwrites the previous copy instead of landing
/// beside it. Called once a fresh install or update has just succeeded — the only moment the
/// manual on disk can be out of date — and best-effort: a failed download is not worth a retry.
fn download_user_manual() {
    let username = get_application_context().local_config.user.username;
    let desktop_dir = chroot_home_dir(Path::new(arch_fs_root()), &username).join("Desktop");
    if fs::create_dir_all(&desktop_dir).is_err() {
        return;
    }

    let url = crate::core::config::user_manual_url();
    let response = reqwest::blocking::get(&url).and_then(|it| it.error_for_status());
    if let Ok(bytes) = response.and_then(|it| it.bytes()) {
        let _ = fs::write(desktop_dir.join("Local Desktop - User Manual.pdf"), &bytes);
    }
}

fn release_pipewire_package_lock() {
    let pacman_conf = Path::new(arch_fs_root()).join("etc/pacman.conf");
    let content = match fs::read_to_string(&pacman_conf) {
        Ok(content) => content,
        Err(error) => {
            log::warn!(
                "Skipping PipeWire pacman unlock; failed to read {}: {error}",
                pacman_conf.display()
            );
            return;
        }
    };

    let updated = remove_pacman_ignore_pkg(&content, PIPEWIRE_LEGACY_LOCK_PACKAGES);
    if updated != content {
        match fs::write(&pacman_conf, updated) {
            Ok(()) => log::info!("Removed the old guest PipeWire package hold from pacman.conf"),
            Err(error) => log::warn!("Failed to remove the PipeWire package hold: {error}"),
        }
    }
}

/// Turnip (Vulkan on KGSL) and Zink built by `patches/build-mesa`, unpacked to
/// `/opt/localdesktop-mesa`. The session's `env.sh` switches to it only when Turnip finds a GPU.
fn setup_guest_mesa(android_app: &AndroidApp) {
    // KGSL is Qualcomm's GPU device and the only one Android lets apps open.
    if fs::OpenOptions::new()
        .read(true)
        .open("/dev/kgsl-3d0")
        .is_err()
    {
        return;
    }

    let asset_name = CString::new(GUEST_MESA_ASSET).expect("Invalid asset name");
    let Some(mut asset) = android_app.asset_manager().open(&asset_name) else {
        return;
    };
    let fs_root = Path::new(arch_fs_root());
    let prefix = fs_root.join("opt/localdesktop-mesa");
    let stamp_path = prefix.join(".asset");
    // Unpack again only when the APK carries a different build.
    let stamp = format!("{} {}", config::VERSION, asset.length());
    if fs::read_to_string(&stamp_path).is_ok_and(|current| current == stamp) {
        return;
    }

    let mut bytes = Vec::with_capacity(asset.length());
    if let Err(error) = asset.read_to_end(&mut bytes) {
        log::warn!("Failed to read {GUEST_MESA_ASSET}: {error}");
        return;
    }
    let _ = fs::remove_dir_all(&prefix);
    if let Err(error) = Archive::new(XzDecoder::new(bytes.as_slice())).unpack(fs_root) {
        log::warn!("Failed to unpack {GUEST_MESA_ASSET}: {error}");
        let _ = fs::remove_dir_all(&prefix);
        return;
    }

    // glvnd finds GLX vendors by library name, so `__GLX_VENDOR_LIBRARY_NAME=localdesktop`
    // needs the library on the default search path.
    let glx = fs_root.join("usr/lib/libGLX_localdesktop.so.0");
    let _ = fs::remove_file(&glx);
    let _ = symlink("/opt/localdesktop-mesa/lib/libGLX_localdesktop.so.0", &glx);

    let _ = fs::write(&stamp_path, stamp);
    log::info!("Installed the guest GPU drivers from {GUEST_MESA_ASSET}");
}

fn setup_pipewire_package_lock(_: &AndroidApp) {
    release_pipewire_package_lock();
}

/// pacman runs `systemd-sysusers` when a package adds a system user, and the way it rewrites
/// `/etc/passwd` and `/etc/group` leaves PRoot's recorded mode at 600. A normal user then can't
/// read them: `whoami` fails, and so do pacman and makepkg. This hook puts the mode back after
/// every transaction.
const ACCOUNT_FILES_HOOK: &str = "[Trigger]
Type = Package
Operation = Install
Operation = Upgrade
Operation = Remove
Target = *

[Action]
Description = Keeping /etc/passwd and /etc/group readable for normal users...
When = PostTransaction
Exec = /usr/bin/chmod 644 /etc/passwd /etc/group
";

fn setup_account_files(_: &AndroidApp) {
    let hooks_dir = Path::new(arch_fs_root()).join("etc/pacman.d/hooks");
    let hook = hooks_dir.join("zz-localdesktop-account-files.hook");
    if fs::read_to_string(&hook).is_ok_and(|current| current == ACCOUNT_FILES_HOOK) {
        return;
    }

    if let Err(error) =
        fs::create_dir_all(&hooks_dir).and_then(|_| fs::write(&hook, ACCOUNT_FILES_HOOK))
    {
        log::warn!("Failed to install the account files pacman hook: {error}");
        return;
    }
    // Fix installs where pacman already ran it.
    ArchProcess {
        command: "chmod 644 /etc/passwd /etc/group".into(),
        user: None,
        log: None,
    }
    .run();
    log::info!("Installed the account files pacman hook");
}

fn setup_firefox_config(_: &AndroidApp) {
    // Create the Firefox root directory if it doesn't exist
    let firefox_root = format!("{}/usr/lib/firefox", arch_fs_root());
    let _ = fs::create_dir_all(&firefox_root).expect("Failed to create Firefox root directory");

    // Create the defaults/pref directory
    let pref_dir = format!("{}/defaults/pref", firefox_root);
    let _ = fs::create_dir_all(&pref_dir).expect("Failed to create Firefox pref directory");

    // Create autoconfig.js in defaults/pref
    let autoconfig_js = r#"pref("general.config.filename", "localdesktop.cfg");
pref("general.config.obscure_value", 0);
pref("general.config.sandbox_enabled", false);
"#;

    let _ = fs::write(format!("{}/autoconfig.js", pref_dir), autoconfig_js)
        .expect("Failed to write Firefox autoconfig.js");

    // Create localdesktop.cfg in the Firefox root directory
    let firefox_cfg = r#"// Auto updated by Local Desktop on each startup, do not edit manually
defaultPref("media.cubeb.sandbox", false);
defaultPref("security.sandbox.content.level", 0);
defaultPref("media.allow-audio-non-utility", true);
defaultPref("media.rdd-process.enabled", false);

try {
  var { SandboxUtils } = ChromeUtils.importESModule("resource://gre/modules/SandboxUtils.sys.mjs");
  SandboxUtils.maybeWarnAboutDisabledContentSandbox = () => {};
  SandboxUtils.observeContentSandboxPref = () => {};
} catch (_) {}
"#; // It is required that the first line of this file is a comment, even if you have nothing to comment. Docs: https://support.mozilla.org/en-US/kb/customizing-firefox-using-autoconfig

    let _ = fs::write(format!("{}/localdesktop.cfg", firefox_root), firefox_cfg)
        .expect("Failed to write Firefox configuration");
}

#[derive(Debug)]
enum KvLine {
    Entry {
        key: String,
        value: String,
        prefix: String,
        delimiter: char,
    },
    Other(String),
}

fn parse_kv_lines(content: &str, delimiter: char) -> Vec<KvLine> {
    content
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
                return KvLine::Other(line.to_string());
            }
            if let Some((left, right)) = line.split_once(delimiter) {
                let key = left.trim().to_string();
                if key.is_empty() {
                    return KvLine::Other(line.to_string());
                }
                let prefix_len = line.len() - trimmed.len();
                let prefix = line[..prefix_len].to_string();
                let value = right.trim().to_string();
                KvLine::Entry {
                    key,
                    value,
                    prefix,
                    delimiter,
                }
            } else {
                KvLine::Other(line.to_string())
            }
        })
        .collect()
}

fn set_kv_value(lines: &mut Vec<KvLine>, key: &str, value: &str, delimiter: char) {
    let mut updated = false;
    for line in lines.iter_mut() {
        if let KvLine::Entry {
            key: entry_key,
            value: entry_value,
            ..
        } = line
        {
            if entry_key == key {
                *entry_value = value.to_string();
                updated = true;
            }
        }
    }
    if !updated {
        lines.push(KvLine::Entry {
            key: key.to_string(),
            value: value.to_string(),
            prefix: String::new(),
            delimiter,
        });
    }
}

fn render_kv_lines(lines: &[KvLine]) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in lines {
        match line {
            KvLine::Entry {
                key,
                value,
                prefix,
                delimiter,
            } => out.push(format!("{}{}{} {}", prefix, key, delimiter, value)),
            KvLine::Other(raw) => out.push(raw.to_string()),
        }
    }
    let mut content = out.join("\n");
    content.push('\n');
    content
}

fn upsert_kv_file(path: &Path, delimiter: char, updates: &[(&str, String)]) {
    let content = fs::read_to_string(path).unwrap_or_default();
    let mut lines = parse_kv_lines(&content, delimiter);
    for (key, value) in updates {
        set_kv_value(&mut lines, key, value, delimiter);
    }
    let content = render_kv_lines(&lines);
    fs::write(path, content).expect("Failed to write key/value file");
}

fn remove_pacman_ignore_pkg(content: &str, packages: &[&str]) -> String {
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();

    let Some(options_start) = lines.iter().position(|line| line.trim() == "[options]") else {
        let mut out = lines.join("\n");
        out.push('\n');
        return out;
    };

    let options_end = lines
        .iter()
        .enumerate()
        .skip(options_start + 1)
        .find(|(_, line)| {
            let trimmed = line.trim();
            trimmed.starts_with('[') && trimmed.ends_with(']')
        })
        .map(|(index, _)| index)
        .unwrap_or(lines.len());

    for line in lines.iter_mut().take(options_end).skip(options_start + 1) {
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            continue;
        }

        let Some((key, existing)) = trimmed.split_once('=') else {
            continue;
        };
        if key.trim() != "IgnorePkg" {
            continue;
        }

        let remaining = existing
            .split_whitespace()
            .filter(|value| !packages.iter().any(|package| package == value))
            .collect::<Vec<_>>()
            .join(" ");
        *line = if remaining.is_empty() {
            "IgnorePkg   =".to_string()
        } else {
            format!("IgnorePkg   = {remaining}")
        };
    }

    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn setup_fake_bwrap(_: &AndroidApp) {
    let fs_root = Path::new(arch_fs_root());
    let wrapper_path = fs_root.join("usr/local/bin/bwrap");

    // bwrap (Bubblewrap) requires Linux user namespaces (CLONE_NEWUSER) which are
    // blocked by Android SELinux. We replace it with a shim that strips all
    // namespace/sandbox flags and directly exec's the target binary.
    // This unblocks glycin-svg (used by Onboard) which sandbox-loads SVG files via bwrap.
    let wrapper = r#"#!/bin/sh
# bwrap shim for proot/Android: namespaces are unavailable, exec directly.
# Strips all bwrap sandbox/namespace/bind flags, then exec's the target binary.
while [ $# -gt 0 ]; do
    case "$1" in
        # Three-argument flags (flag + src/key + dest/value)
        --ro-bind|--bind|--dev-bind|--bind-try|--ro-bind-try|--dev-bind-try|\
        --file|--bind-data|--ro-bind-data|--symlink|\
        --setenv|--chmod) shift 3 ;;
        # Two-argument flags (flag + single arg)
        --tmpfs|--proc|--dir|\
        --unsetenv|--perms|--cap-add|--cap-drop|\
        --seccomp|--add-seccomp-fd|--info-fd|--json-status-fd|\
        --block-fd|--userns-block-fd|--userns|--userns2|\
        --pidns|--chdir|--dev|--mqueue) shift 2 ;;
        # Zero-argument flags
        --unshare-all|--unshare-user|--unshare-user-try|--unshare-pid|\
        --unshare-ipc|--unshare-net|--unshare-uts|--unshare-cgroup|\
        --unshare-cgroup-try|--share-net|--remount-ro|\
        --as-pid-1|--die-with-parent|--new-session|--clearenv) shift ;;
        --) shift; break ;;
        *) break ;;
    esac
done
exec "$@"
"#;

    let _ = fs::create_dir_all(
        wrapper_path
            .parent()
            .expect("Failed to read bwrap wrapper parent directory"),
    );
    fs::write(&wrapper_path, wrapper).expect("Failed to write bwrap wrapper");
    fs::set_permissions(&wrapper_path, fs::Permissions::from_mode(0o755))
        .expect("Failed to mark bwrap wrapper executable");
}

fn setup_chromium_no_sandbox(_: &AndroidApp) {
    let fs_root = Path::new(arch_fs_root());

    // Chromium's sandbox needs CLONE_NEWUSER, which Android SELinux blocks, so every
    // Chromium/Electron app has to be started with --no-sandbox. Electron apps pick that up
    // from ELECTRON_DISABLE_SANDBOX (exported by startxfce4-localdesktop), but Chromium itself
    // only takes the flag, and its desktop entry hardcodes an absolute path that a
    // /usr/local/bin wrapper cannot intercept. So shadow the affected application entries in
    // the user's own XDG directory, re-running every session to catch newly installed apps.
    write_executable(
        &fs_root.join("usr/local/bin/localdesktop-no-sandbox-entries"),
        r#"#!/bin/sh
target_dir="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
mkdir -p "$target_dir" || exit 0

for src in /usr/share/applications/*.desktop /usr/local/share/applications/*.desktop; do
    [ -f "$src" ] || continue

    prog=$(sed -n 's/^Exec=//p' "$src" | head -n1 | awk '{print $1}')
    [ -n "$prog" ] || continue
    case "$prog" in
        /*) bin="$prog" ;;
        *) bin=$(command -v "$prog" 2>/dev/null) || continue ;;
    esac
    bin=$(readlink -f "$bin" 2>/dev/null)
    [ -n "$bin" ] || continue

    # Every Chromium/Electron build ships the setuid sandbox helper next to its binary,
    # or one level up when the launcher lives in a bin/ subdirectory.
    dir=$(dirname "$bin")
    [ -e "$dir/chrome-sandbox" ] || [ -e "$dir/../chrome-sandbox" ] || continue

    dst="$target_dir/$(basename "$src")"
    # Leave alone anything the user wrote themselves.
    if [ -e "$dst" ] && ! grep -q '^X-LocalDesktop-NoSandbox=' "$dst"; then
        continue
    fi

    awk '
        /^\[Desktop Entry\]/ && !seen { print; print "X-LocalDesktop-NoSandbox=true"; seen = 1; next }
        /^Exec=/ && !/--no-sandbox/ { sub(/^Exec=[^ ]+/, "& --no-sandbox") }
        { print }
    ' "$src" > "$dst"
done
"#,
    );

    // Same flag for terminal launches, following the /usr/local/bin PATH-priority pattern.
    write_executable(
        &fs_root.join("usr/local/bin/chromium"),
        r#"#!/bin/sh
[ -x /usr/bin/chromium ] || { echo "chromium is not installed" >&2; exit 127; }
exec /usr/bin/chromium --no-sandbox "$@"
"#,
    );
}

fn setup_onboard_signal_fix(_: &AndroidApp) {
    let fs_root = Path::new(arch_fs_root());
    let wrapper_path = fs_root.join("usr/local/bin/onboard");

    // proot intercepts fstat() on socket fds and follows /proc/self/fd/N which points
    // to "socket:[inode]" — not a real path. Python 3.14's signal.set_wakeup_fd()
    // calls fstat(fd) to validate the wakeup socket, which fails with ENOENT under proot.
    // We install a wrapper at /usr/local/bin/onboard (higher PATH priority than /usr/sbin)
    // that monkey-patches signal.set_wakeup_fd to swallow OSError before launching the
    // real Onboard binary.
    let wrapper = r#"#!/usr/bin/python3
# Onboard wrapper for proot/Android: patches signal.set_wakeup_fd to handle
# OSError (ENOENT) caused by proot's fstat translation on socket file descriptors.
import signal as _signal
_orig_swf = _signal.set_wakeup_fd
def _safe_swf(fd, **kwargs):
    try:
        return _orig_swf(fd, **kwargs)
    except OSError:
        return -1
_signal.set_wakeup_fd = _safe_swf

import runpy, sys
sys.argv[0] = '/usr/sbin/onboard'
runpy.run_path('/usr/sbin/onboard', run_name='__main__')
"#;

    let _ = fs::create_dir_all(
        wrapper_path
            .parent()
            .expect("Failed to read onboard wrapper parent directory"),
    );
    fs::write(&wrapper_path, wrapper).expect("Failed to write onboard wrapper");
    fs::set_permissions(&wrapper_path, fs::Permissions::from_mode(0o755))
        .expect("Failed to mark onboard wrapper executable");
}

fn chroot_home_dir(fs_root: &Path, username: &str) -> PathBuf {
    if username == "root" {
        fs_root.join("root")
    } else {
        fs_root.join(format!("home/{username}"))
    }
}

fn write_executable(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(path, contents).expect("Failed to write executable script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .expect("Failed to mark executable script");
}

/// Map Android density to a whole-number UI scale factor (same baseline as the old LXQt setup).
fn android_ui_scale(density_dpi: i32) -> i32 {
    ((density_dpi as f32) / 160.0 * 1.1).max(1.0).round() as i32
}

/// GSettings defaults for the guest, in `/usr/share/glib-2.0/schemas`.
const GSCHEMA_OVERRIDE: &str = "90_localdesktop.gschema.override";

fn setup_xfce_wayland(android_app: &AndroidApp) {
    let fs_root = Path::new(arch_fs_root());
    let username = get_application_context().local_config.user.username;
    let home_dir = chroot_home_dir(fs_root, &username);
    let labwc_dir = home_dir.join(".config/xfce4/labwc");

    let ui_scale = android_ui_scale(density_dpi(android_app));
    // Xft uses 96 as the default logical DPI; multiply by scale for HiDPI fonts.
    let xft_dpi = ui_scale * 96;

    // Still useful for Xwayland clients started by labwc.
    let xresources_path = home_dir.join(".Xresources");
    let _ = fs::create_dir_all(
        xresources_path
            .parent()
            .expect("Failed to read Xresources parent directory"),
    );
    upsert_kv_file(&xresources_path, ':', &[("Xft.dpi", xft_dpi.to_string())]);

    // xfconf is read when xfce4-session starts; agent toggles must exist before launch
    // (https://docs.xfce.org/xfce/xfce4-session/advanced — SSH and GPG Agents).
    let xfconf_dir = home_dir.join(".config/xfce4/xfconf/xfce-perchannel-xml");
    let _ = fs::create_dir_all(&xfconf_dir);
    fs::write(
        xfconf_dir.join("xfce4-session.xml"),
        r#"<?xml version="1.0" encoding="UTF-8"?>

<channel name="xfce4-session" version="1.0">
  <property name="startup" type="empty">
    <property name="ssh-agent" type="empty">
      <property name="enabled" type="bool" value="false"/>
    </property>
    <property name="gpg-agent" type="empty">
      <property name="enabled" type="bool" value="false"/>
    </property>
  </property>
</channel>
"#,
    )
    .expect("Failed to write xfce4-session xfconf defaults");
    fs::write(
        xfconf_dir.join("xsettings.xml"),
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>

<channel name="xsettings" version="1.0">
  <property name="Xft" type="empty">
    <property name="DPI" type="int" value="{xft_dpi}"/>
  </property>
</channel>
"#
        ),
    )
    .expect("Failed to write xsettings xfconf defaults");

    // https://docs.xfce.org/xfce/getting-started — `startxfce4 --wayland` starts the
    // session manager, panel, compositor (labwc), and desktop manager.
    write_executable(
        &fs_root.join("usr/local/bin/startxfce4-localdesktop"),
        &format!(
            r#"#!/bin/sh
# Pick up our GSettings defaults (see {GSCHEMA_OVERRIDE}) until a pacman hook recompiles them.
schemas=/usr/share/glib-2.0/schemas
[ "$schemas/{GSCHEMA_OVERRIDE}" -nt "$schemas/gschemas.compiled" ] && glib-compile-schemas "$schemas"
export PIPEWIRE_RUNTIME_DIR={PIPEWIRE_GUEST_RUNTIME_DIR}
export PULSE_SERVER={PULSE_GUEST_SERVER}
: "${{XDG_RUNTIME_DIR:={PIPEWIRE_GUEST_RUNTIME_DIR}}}"
export XDG_RUNTIME_DIR
# Electron adds --no-sandbox when this is set; Android has no user namespaces for it to use.
export ELECTRON_DISABLE_SANDBOX=1
# GPU acceleration on Qualcomm devices (Turnip and Zink), when the GPU is supported.
[ -r /opt/localdesktop-mesa/env.sh ] && . /opt/localdesktop-mesa/env.sh
exec startxfce4 --wayland "$@"
"#
        ),
    );

    // Runs from ~/.config/autostart once xfsettingsd is up; reinforces pre-seeded /Xft/DPI and
    // refreshes the --no-sandbox application entries for anything installed since last session.
    write_executable(
        &fs_root.join("usr/local/bin/localdesktop-xfce-session-init"),
        &format!(
            r#"#!/bin/sh
for _ in $(seq 1 50); do
    xfconf-query -c xsettings -lv >/dev/null 2>&1 && break
    sleep 0.1
done

xfconf-query -c xsettings -p /Xft/DPI -n -t int -s {xft_dpi} 2>/dev/null || \
xfconf-query -c xsettings -p /Xft/DPI -t int -s {xft_dpi}

# labwc gives keyboard focus to a top-layer panel each time it maps, and an auto-hiding dock maps
# again whenever a window moves over or away from it, taking focus from the window being typed in.
xfconf-query -c xfce4-panel -p /panels/panel-2/autohide-behavior -s 0 2>/dev/null

/usr/local/bin/localdesktop-no-sandbox-entries
"#
        ),
    );

    // Squeekboard notices when a text field gets focus, through labwc's input-method protocol, and
    // types itself or has the Android keyboard type instead (see `localdesktop-keyboard-relay`).
    let _ = fs::write(
        fs_root
            .join("usr/share/glib-2.0/schemas")
            .join(GSCHEMA_OVERRIDE),
        "[org.gnome.desktop.a11y.applications]\nscreen-keyboard-enabled=true\n",
    );
    // For apps that don't report focused text fields (X11 apps, for one).
    write_executable(
        &fs_root.join("usr/local/bin/localdesktop-keyboard"),
        r#"#!/bin/sh
LOCALDESKTOP_TOUCH_KEYBOARD=1
. /tmp/localdesktop-output 2>/dev/null
if [ "$LOCALDESKTOP_TOUCH_KEYBOARD" = 0 ]; then
    touch /tmp/localdesktop-keyboard
    exit
fi
osk() { gdbus call --session --dest sm.puri.OSK0 --object-path /sm/puri/OSK0 "$@"; }
case "$(osk --method org.freedesktop.DBus.Properties.Get sm.puri.OSK0 Visible 2>/dev/null)" in
    *true*) osk --method sm.puri.OSK0.SetVisible false >/dev/null ;;
    *) osk --method sm.puri.OSK0.SetVisible true >/dev/null ;;
esac
"#,
    );
    let applications_dir = fs_root.join("usr/local/share/applications");
    let _ = fs::create_dir_all(&applications_dir);
    let _ = fs::write(
        applications_dir.join("localdesktop-keyboard.desktop"),
        r#"[Desktop Entry]
Type=Application
Name=On-screen keyboard
Comment=Show the on-screen keyboard
Exec=/usr/local/bin/localdesktop-keyboard
Icon=input-keyboard
Terminal=false
Categories=Utility;Accessibility;
"#,
    );

    let desktop_dir = home_dir.join("Desktop");
    let _ = fs::create_dir_all(&desktop_dir);

    // Desktop items are seeded create-if-missing (this runs on every start): write only
    // when absent, so we never clobber the user's
    // edits or re-create on every launch. Deleting an item re-seeds it next launch,
    // same as the rest of the managed environment.
    let online_docs = desktop_dir.join("localdesktop-online-docs.desktop");
    if !online_docs.exists() {
        let _ = fs::write(
            &online_docs,
            format!(
                r#"[Desktop Entry]
Version=1.0
Type=Application
Name=Local Desktop - Online Docs
Comment=Open the Local Desktop documentation website
Exec=firefox {DOCS_HOME_URL}
Icon=firefox
Terminal=false
StartupNotify=true
"#
            ),
        );
    }
    // Remove the launcher's former name so existing installs pick up the rename.
    let _ = fs::remove_file(desktop_dir.join("localdesktop-documentation.desktop"));

    // Open PDFs (e.g. the manual below) in Evince instead of Firefox. Create-if-missing
    // so we don't stomp a user's own default-app choices.
    let mimeapps = home_dir.join(".config/mimeapps.list");
    if !mimeapps.exists() {
        let _ = fs::write(
            &mimeapps,
            "[Default Applications]\napplication/pdf=org.gnome.Evince.desktop\n",
        );
    }

    let autostart_dir = home_dir.join(".config/autostart");
    let _ = fs::create_dir_all(&autostart_dir);

    fs::write(
        autostart_dir.join("localdesktop-xfce-session-init.desktop"),
        r#"[Desktop Entry]
Version=1.0
Type=Application
Name=Local Desktop Xfce Session Init
Comment=Apply HiDPI font scaling and refresh sandbox-free application entries
Exec=/usr/local/bin/localdesktop-xfce-session-init
Terminal=false
OnlyShowIn=XFCE;
X-GNOME-Autostart-enabled=true
"#,
    )
    .expect("Failed to write Xfce session init autostart entry");

    fs::write(
        autostart_dir.join("localdesktop-squeekboard.desktop"),
        r#"[Desktop Entry]
Version=1.0
Type=Application
Name=On-screen keyboard
Comment=Show a keyboard when a text field gets focus
Exec=squeekboard
Terminal=false
OnlyShowIn=XFCE;
X-GNOME-Autostart-enabled=true
"#,
    )
    .expect("Failed to write Squeekboard autostart entry");

    // xfce4-power-manager expects host power interfaces that proot cannot provide.
    fs::write(
        autostart_dir.join("xfce4-power-manager.desktop"),
        r#"[Desktop Entry]
Type=Application
Name=Power Manager
Hidden=true
OnlyShowIn=XFCE;
"#,
    )
    .expect("Failed to disable xfce4-power-manager autostart");

    let _ = fs::remove_file(autostart_dir.join("localdesktop-xfce-scale.desktop"));
    let _ = fs::remove_file(autostart_dir.join("localdesktop-wlroots-output.desktop"));
    let _ = fs::remove_file(fs_root.join("usr/local/bin/localdesktop-xfce-scale"));

    // labwc runs wlr-randr from its autostart script once the compositor owns the output
    // (labwc-config.5). Xfce stores labwc config under ~/.config/xfce4/labwc/.
    //
    // Host geometry is written to /tmp/localdesktop-output by the Android compositor before
    // launch; the script waits for that file instead of applying a hardcoded fallback mode.
    write_executable(
        &fs_root.join("usr/local/bin/localdesktop-wlroots-output"),
        &format!(
            r#"#!/bin/sh
# Keep labwc's wlroots output aligned with the Android host window.
state_file="/tmp/localdesktop-output"
lock_file="/tmp/localdesktop-wlroots-output.pid"
fallback_scale="{ui_scale}"

if [ -r "$lock_file" ]; then
    old_pid=$(cat "$lock_file" 2>/dev/null)
    if [ -n "$old_pid" ] && kill -0 "$old_pid" 2>/dev/null; then
        exit 0
    fi
fi
echo "$$" > "$lock_file"
trap 'rm -f "$lock_file"' EXIT INT TERM

first_output() {{
    wlr-randr 2>/dev/null | awk 'NF > 0 && $1 !~ /^Modes:/ && $1 !~ /^Current:/ && $1 !~ /^Position:/ && $1 !~ /^Transform:/ && $1 !~ /^Scale:/ {{ print $1; exit }}'
}}

read_output_state() {{
    target_mode=""
    target_scale="$fallback_scale"
    if [ -r "$state_file" ]; then
        . "$state_file"
        target_mode="${{LOCALDESKTOP_OUTPUT_MODE:-}}"
        target_scale="${{LOCALDESKTOP_OUTPUT_SCALE:-$target_scale}}"
    fi
    case "$target_mode" in
        *x*) ;;
        *) return 1 ;;
    esac
    case "$target_scale" in
        ''|*[!0-9]*) target_scale="$fallback_scale" ;;
    esac
}}

apply_output() {{
    output="$1"
    wlr-randr --output "$output" --custom-mode "${{target_mode}}@60Hz" --scale "$target_scale" >/dev/null 2>&1 && return 0
    wlr-randr --output "$output" --custom-mode "$target_mode" --scale "$target_scale" >/dev/null 2>&1 && return 0
    wlr-randr --output "$output" --mode "$target_mode" --scale "$target_scale" >/dev/null 2>&1 && return 0
    wlr-randr --output "$output" --scale "$target_scale" >/dev/null 2>&1 && return 0
    return 1
}}

last_state=""
while true; do
    if ! read_output_state; then
        sleep 0.2
        continue
    fi
    # Only query labwc when the host wrote a new size or scale; spawning wlr-randr every
    # second costs a steady few percent of a core under proot.
    state="$target_mode $target_scale"
    if [ "$state" != "$last_state" ]; then
        output=$(first_output)
        if [ -n "$output" ] && apply_output "$output"; then
            last_state="$state"
        fi
    fi
    sleep 1
done
"#
        ),
    );

    let _ = fs::create_dir_all(&labwc_dir);
    // Nested on our compositor: reuse the parent wl_output mode when possible (labwc-config.5).
    fs::write(
        labwc_dir.join("rc.xml"),
        r#"<?xml version="1.0"?>
<labwc_config>
  <core>
    <reuseOutputMode>yes</reuseOutputMode>
  </core>
</labwc_config>
"#,
    )
    .expect("Failed to write labwc rc.xml defaults");
    // Unless it is to type (see `write_guest_output_state`), Squeekboard only tells when a text
    // field gets focus: put it away and have the app open the Android keyboard instead.
    write_executable(
        &fs_root.join("usr/local/bin/localdesktop-keyboard-relay"),
        r#"#!/bin/sh
state_file=/tmp/localdesktop-output
request_file=/tmp/localdesktop-keyboard
osk() { gdbus call --session --dest sm.puri.OSK0 --object-path /sm/puri/OSK0 "$@"; }
while true; do
    gdbus monitor --session --dest sm.puri.OSK0 --object-path /sm/puri/OSK0 | while read -r line; do
        case "$line" in
            *"'Visible': <true>"*) ;;
            *) continue ;;
        esac
        LOCALDESKTOP_TOUCH_KEYBOARD=1
        . "$state_file" 2>/dev/null
        [ "$LOCALDESKTOP_TOUCH_KEYBOARD" = 0 ] || continue
        osk --method sm.puri.OSK0.SetVisible false >/dev/null
        touch "$request_file"
    done
    sleep 1
done
"#,
    );
    // labwc doesn't pass its clipboard on to our compositor, so share it with the app through
    // a FIFO and a file instead (see `src/android/clipboard.rs`). Text and images; passwords that
    // a password manager marks as sensitive stay in Linux.
    write_executable(
        &fs_root.join("usr/local/bin/localdesktop-clipboard"),
        r#"#!/bin/sh
dir=/tmp/localdesktop-clipboard
lock_file=/tmp/localdesktop-clipboard.pid

command -v wl-copy >/dev/null 2>&1 && command -v wl-paste >/dev/null 2>&1 || exit 0
if [ -r "$lock_file" ]; then
    old_pid=$(cat "$lock_file" 2>/dev/null)
    if [ -n "$old_pid" ] && kill -0 "$old_pid" 2>/dev/null; then
        exit 0
    fi
fi
echo "$$" > "$lock_file"

# Always a new FIFO: the app sees it appear, and sends what was copied on Android meanwhile.
mkdir -p "$dir"
rm -f "$dir/in" "$dir/in.mime" "$dir/out" "$dir/out.mime"
mkfifo "$dir/in"

# Linux to Android: the app reacts when a new selection is renamed to "out".
# Watch text and images separately so wl-paste sees both text and image-only selections.
for mime in image/png image/jpeg image/webp; do
    while true; do
        wl-paste --type "$mime" --watch sh -c '
            [ "${CLIPBOARD_STATE:-data}" = data ] || exit 0
            cat > "$0/out.tmp" || exit 0
            [ -s "$0/out.tmp" ] || { rm -f "$0/out.tmp"; exit 0; }
            printf "%s\n" "$1" > "$0/out.mime"
            mv -f "$0/out.tmp" "$0/out"' "$dir" "$mime"
        sleep 1
    done &
done
while true; do
    wl-paste --no-newline --type text --watch sh -c '
        [ "${CLIPBOARD_STATE:-data}" = data ] || exit 0
        types=$(wl-paste --list-types 2>/dev/null) || exit 0
        for img in image/png image/jpeg image/webp; do
            case "
$types
" in
                *"
$img
"*) exit 0 ;;
            esac
        done
        cat > "$0/out.tmp" || exit 0
        [ -s "$0/out.tmp" ] || { rm -f "$0/out.tmp"; exit 0; }
        printf "text/plain;charset=utf-8\n" > "$0/out.mime"
        mv -f "$0/out.tmp" "$0/out"' "$dir"
    sleep 1
done &

# Android to Linux: blocks, without using the CPU, until the app writes what was copied.
while true; do
    exec 3< "$dir/in" || { sleep 1; continue; }
    mime=$(cat "$dir/in.mime" 2>/dev/null)
    [ -n "$mime" ] || mime="text/plain;charset=utf-8"
    wl-copy --type "$mime" <&3 || sleep 1
    exec 3<&-
done
"#,
    );
    write_executable(
        &labwc_dir.join("autostart"),
        r#"#!/bin/sh
/usr/local/bin/localdesktop-wlroots-output >/tmp/localdesktop-wlroots-output.log 2>&1 &
/usr/local/bin/localdesktop-keyboard-relay >/tmp/localdesktop-keyboard-relay.log 2>&1 &
/usr/local/bin/localdesktop-clipboard >/tmp/localdesktop-clipboard.log 2>&1 &
"#,
    );

    // Arch wiki: lock prevents startxfce4 from overwriting custom labwc environment.
    // https://wiki.archlinux.org/title/Xfce#Using_labwc_custom_keymaps
    fs::write(
        labwc_dir.join("environment"),
        "XDG_SESSION_TYPE=wayland\nXDG_CURRENT_DESKTOP=XFCE\n",
    )
    .expect("Failed to write labwc environment file");
    fs::write(labwc_dir.join("lock"), "").expect("Failed to write labwc environment lock file");

    let _ = fs::remove_file(home_dir.join(".config/labwc/autostart"));
}
fn fix_xkb_symlink(_: &AndroidApp) {
    let fs_root = Path::new(arch_fs_root());
    let xkb_path = fs_root.join("usr/share/X11/xkb");

    if let Ok(meta) = fs::symlink_metadata(&xkb_path) {
        if meta.file_type().is_symlink() {
            if let Ok(target) = fs::read_link(&xkb_path) {
                if target.is_absolute() {
                    log::info!(
                        "Absolute symlink target detected: {} -> {}. This is a problem because libxkbcommon is loaded in NDK, whose / is not Arch FS root!",
                        xkb_path.display(),
                        target.display()
                    );
                    // Compute the relative path from /usr/share/X11/xkb to /usr/share/xkeyboard-config-2
                    // Both are inside the chroot, so strip the fs_root prefix
                    let xkb_inside = Path::new("/usr/share/X11/xkb");
                    let target_inside = Path::new("/usr/share/xkeyboard-config-2");
                    let rel_target = diff_paths(target_inside, xkb_inside.parent().unwrap())
                        .unwrap_or_else(|| target_inside.to_path_buf());
                    log::info!(
                        "Fixing with new relative symlink: {} -> {}",
                        xkb_path.display(),
                        rel_target.display()
                    );
                    // Remove the old symlink
                    let _ = fs::remove_file(&xkb_path);
                    // Create the new relative symlink
                    if let Err(e) = symlink(&rel_target, &xkb_path) {
                        log::warn!("Failed to create relative symlink for xkb: {e}");
                    }
                }
            }
        }
    }
}

pub fn setup(android_app: AndroidApp, proxy: EventLoopProxy<AppUserEvent>) -> PolarBearBackend {
    if !ArchProcess::is_supported(&android_app) {
        log::info!("PRoot support check failed, showing Device Unsupported page");
        return PolarBearBackend::WebView(WebviewBackend::unsupported());
    }

    let needs_rootfs = rootfs_missing();
    if !needs_rootfs {
        simulate_linux_sysdata(&android_app);
        if desktop_installed() {
            apply_fixes(&android_app);
            return PolarBearBackend::Wayland(wayland_backend(android_app));
        }
    }

    let mut steps = Vec::new();
    if needs_rootfs {
        steps.extend([Step::Download, Step::Unpack]);
    }
    steps.extend([Step::Packages, Step::Start]);

    let titles: Vec<_> = steps.iter().map(|s| (s.title(), s.weight())).collect();
    let reporter = Reporter::new(&titles, &get_application_context().data_dir.join("setup.log"));
    if needs_rootfs && rootfs_archive().exists() {
        reporter.set_weight(0, 0.0);
    }
    let backend = WebviewBackend::build(reporter.clone());
    thread::spawn(move || run_setup(android_app, proxy, reporter, steps));
    PolarBearBackend::WebView(backend)
}

fn run_setup(
    android_app: AndroidApp,
    proxy: EventLoopProxy<AppUserEvent>,
    reporter: Reporter,
    steps: Vec<Step>,
) {
    loop {
        let result = panic::catch_unwind(AssertUnwindSafe(|| {
            run_steps(&android_app, &reporter, &steps)
        }))
        .unwrap_or_else(|panic| {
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
                let _ = proxy.send_event(AppUserEvent::SetupFinished);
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

fn run_steps(android_app: &AndroidApp, r: &Reporter, steps: &[Step]) -> Result<(), String> {
    for (i, step) in steps.iter().enumerate() {
        r.start(i);
        match step {
            Step::Download => download_rootfs(r, i)?,
            Step::Unpack => unpack_rootfs(r, i)?,
            Step::Packages => install_packages(r, i)?,
            Step::Start => {
                r.update(i, 0.5, "Applying the Local Desktop settings");
                apply_fixes(android_app);
            }
        }
        r.done(i);
    }
    Ok(())
}

fn apply_fixes(android_app: &AndroidApp) {
    for fix in FIXES {
        fix(android_app);
    }
}

pub fn wayland_backend(android_app: AndroidApp) -> WaylandBackend {
    WaylandBackend {
        compositor: Compositor::build().expect("Failed to build compositor"),
        graphic_renderer: None,
        clock: Clock::new(),
        key_counter: 0,
        guest_scale_factor: scale_factor(&android_app),
        refresh_millihz: refresh_rate_millihz(&android_app),
        touch_points: std::collections::HashMap::new(),
        scroll_centroid: None,
        touch_mode: TouchMode::Undecided,
        touch_down_position: None,
        touch_down_time: None,
        touch_slop_px: touch_slop_px(&android_app),
        long_press_timeout_ms: long_press_timeout_ms(&android_app),
        pointer_pressed: false,
        watcher: None,
        frame_clock: None,
        rendered_since_vsync: false,
        touch_fingers: 0,
        cursor_position: (0.0, 0.0).into(),
        external_buttons: 0,
        keyboard_inset: 0,
        android_app,
    }
}
