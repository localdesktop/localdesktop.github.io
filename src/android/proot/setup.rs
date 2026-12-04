use super::process::GuestProcess;
use crate::{
    android::{
        app::build::PolarBearBackend,
        backend::{
            wayland::{Compositor, TouchMode, WaylandBackend},
            webview::{ErrorVariant, WebviewBackend},
        },
        utils::application_context::get_application_context,
        utils::ndk::{
            density_dpi, device_model, long_press_timeout_ms, refresh_rate_millihz, scale_factor,
            screen_size_px, touch_slop_px,
        },
    },
    core::{
        config::{self, CommandConfig, ROOTFS_DIR, ROOTFS_URL},
        guest::{self, DeviceType},
    },
};
use pathdiff::diff_paths;
use smithay::utils::Clock;
use std::{
    ffi::CString,
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    os::unix::fs::{symlink, PermissionsExt},
    path::Path,
    process,
    sync::{
        mpsc::{self, Sender},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tar::Archive;
use winit::platform::android::activity::AndroidApp;
use xz2::read::XzDecoder;

#[derive(Debug)]
pub enum SetupMessage {
    Progress(String),
    Error(String),
}

pub struct SetupOptions {
    pub android_app: AndroidApp,
    pub mpsc_sender: Sender<SetupMessage>,
}

/// Setup is a process that should be done **only once** when the user installed the app.
/// The setup process consists of several stages.
/// Each stage is a function that takes the `SetupOptions` and returns a `StageOutput`.
type SetupStage = Box<dyn Fn(&SetupOptions) -> StageOutput + Send>;

/// Each stage should indicate whether the associated task is done previously or not.
/// Thus, it should return a finished status if the task is done, so that the setup process can move on to the next stage.
/// Otherwise, it should return a `JoinHandle`, so that the setup process can wait for the task to finish, but not block the main thread so that the setup progress can be reported to the user.
///
/// For coding agents: READ THIS BEFORE ADDING WORK HERE.
/// - Heavy/long work belongs inside the spawned thread of a returned `Some(JoinHandle)`, so it runs once at install and surfaces as setup progress.
/// - Simple/light tasks or important settings that must be run every launch (e.g. the Firefox config) can be done inline on the `None` path.
type StageOutput = Option<JoinHandle<()>>;

const GUEST_MESA_ASSET: &str = "guest-mesa.tar.xz";
/// See `patches/guest-shim`.
const SHIM: &[u8] = include_bytes!("../../../assets/libandrolomiri-shim.so");
const TWEAK_TOOL_ASSET: &str = "lomiri-tweak-tool.tar.xz";

fn simulate_linux_sysdata_stage(options: &SetupOptions) -> StageOutput {
    let fs_root = config::guest_root();
    let mpsc_sender = options.mpsc_sender.clone();

    // Android denies reading /proc/bus/pci/devices, and libpci exits on that inside Firefox's
    // GPU probe, which then turns off hardware rendering and WebGL. An empty list lets it go on.
    let pci_devices = fs_root.join("proc/.pci_devices");
    if fs_root.join("proc").is_dir() && !pci_devices.exists() {
        let _ = fs::write(&pci_devices, "");
    }

    if !fs_root.join("proc/.version").exists() {
        return Some(thread::spawn(move || {
            mpsc_sender
                .send(SetupMessage::Progress(
                    "Simulating Linux system data...".to_string(),
                ))
                .expect(&format!("Failed to send log message"));

            // Create necessary directories - don't fail if they already exist
            let _ = fs::create_dir_all(fs_root.join("proc"));
            let _ = fs::create_dir_all(fs_root.join("sys"));
            let _ = fs::create_dir_all(fs_root.join("sys/.empty"));

            // Set permissions - only try to set permissions if we're on Unix and have the capability
            #[cfg(unix)]
            {
                // Try to set permissions, but don't fail if we can't
                let _ =
                    fs::set_permissions(fs_root.join("proc"), fs::Permissions::from_mode(0o700));
                let _ = fs::set_permissions(fs_root.join("sys"), fs::Permissions::from_mode(0o700));
                let _ = fs::set_permissions(
                    fs_root.join("sys/.empty"),
                    fs::Permissions::from_mode(0o700),
                );
            }

            // Create fake proc files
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
                let _ = fs::write(fs_root.join(path), content)
                    .expect(&format!("Permission denied while writing to {}", path));
            }
        }));
    }
    None
}

fn setup_machine_id(_: &SetupOptions) -> StageOutput {
    let fs_root = config::guest_root();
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

    None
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

/// Turnip (Vulkan on KGSL) and Zink built by `patches/build-mesa`, unpacked to
/// `/opt/androlomiri-mesa`. The session's `env.sh` switches to it only when Turnip finds a GPU.
fn setup_guest_mesa(options: &SetupOptions) -> StageOutput {
    // KGSL is Qualcomm's GPU device and the only one Android lets apps open.
    if fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/kgsl-3d0")
        .is_err()
    {
        log::info!("No usable /dev/kgsl-3d0 (not a Qualcomm Adreno GPU), skipping the guest GPU drivers");
        return None;
    }

    let fs_root = config::guest_root();
    let prefix = fs_root.join("opt/androlomiri-mesa");
    if !unpack_guest_asset(options, GUEST_MESA_ASSET, &prefix) {
        return None;
    }

    // glvnd finds GLX vendors by library name, so `__GLX_VENDOR_LIBRARY_NAME=androlomiri`
    // needs the library on the default search path.
    let glx = fs_root.join("usr/lib/libGLX_androlomiri.so.0");
    let _ = fs::remove_file(&glx);
    let _ = symlink("/opt/androlomiri-mesa/lib/libGLX_androlomiri.so.0", &glx);

    log::info!("Installed the guest GPU drivers from {GUEST_MESA_ASSET}");
    None
}

fn setup_firefox_config(_: &SetupOptions) -> StageOutput {
    // Create the Firefox root directory if it doesn't exist
    let firefox_root = config::guest_root().join("usr/lib/firefox").display().to_string();
    let _ = fs::create_dir_all(&firefox_root).expect("Failed to create Firefox root directory");

    // Create the defaults/pref directory
    let pref_dir = format!("{}/defaults/pref", firefox_root);
    let _ = fs::create_dir_all(&pref_dir).expect("Failed to create Firefox pref directory");

    // Create autoconfig.js in defaults/pref
    let autoconfig_js = r#"pref("general.config.filename", "androlomiri.cfg");
pref("general.config.obscure_value", 0);
pref("general.config.sandbox_enabled", false);
"#;

    let _ = fs::write(format!("{}/autoconfig.js", pref_dir), autoconfig_js)
        .expect("Failed to write Firefox autoconfig.js");

    // Create androlomiri.cfg in the Firefox root directory
    let firefox_cfg = r#"// Auto updated by AndroLomiri on each startup, do not edit manually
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

    let _ = fs::write(format!("{}/androlomiri.cfg", firefox_root), firefox_cfg)
        .expect("Failed to write Firefox configuration");

    None
}

fn setup_fake_bwrap(_: &SetupOptions) -> StageOutput {
    let fs_root = config::guest_root();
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

    None
}

fn write_executable(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(path, contents).expect("Failed to write executable script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .expect("Failed to mark executable script");
}

fn fix_xkb_symlink(options: &SetupOptions) -> StageOutput {
    let fs_root = config::guest_root();
    let xkb_path = fs_root.join("usr/share/X11/xkb");
    let mpsc_sender = options.mpsc_sender.clone();

    if let Ok(meta) = fs::symlink_metadata(&xkb_path) {
        if meta.file_type().is_symlink() {
            if let Ok(target) = fs::read_link(&xkb_path) {
                if target.is_absolute() {
                    log::info!(
                        "Absolute symlink target detected: {} -> {}. This is a problem because libxkbcommon is loaded in NDK, whose / is not the guest root!",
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
                        mpsc_sender
                            .send(SetupMessage::Error(format!(
                                "Failed to create relative symlink for xkb: {}",
                                e
                            )))
                            .unwrap_or(());
                    }
                }
            }
        }
    }
    None
}

const PIPEWIRE_GUEST_LOCK_PACKAGES: &[&str] = &[
    "libpipewire-0.3-0t64",
    "libpipewire-0.3-modules",
    "libspa-0.2-modules",
    "pipewire",
    "pipewire-alsa",
    "pipewire-audio",
    "pipewire-bin",
    "pipewire-pulse",
    "gstreamer1.0-pipewire",
    "wireplumber",
];

/// Records which packages are held, so the hold is not redone on every launch.
const PIPEWIRE_HOLD_MARKER: &str = "var/lib/androlomiri/pipewire-held";

/// The rootfs archive is a few hundred MB, so a flaky mobile connection must not cost a restart
/// from zero: an interrupted download resumes from the bytes already on disk.
fn download_rootfs(dest: &Path, sender: &Sender<SetupMessage>) -> Result<(), String> {
    let existing = fs::metadata(dest).map(|it| it.len()).unwrap_or(0);
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .timeout(None)
        .build()
        .map_err(|e| e.to_string())?;
    let mut request = client.get(ROOTFS_URL);
    if existing > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={existing}-"));
    }
    let mut response = request.send().map_err(|e| e.to_string())?;

    let status = response.status();
    if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        return Ok(()); // The whole file is already here.
    }
    if !status.is_success() {
        return Err(format!("the server answered {status}"));
    }

    let resumed = status == reqwest::StatusCode::PARTIAL_CONTENT;
    let mut downloaded = if resumed { existing } else { 0 };
    let total_size = response.content_length().map_or(0, |len| len + downloaded);
    let mut file = if resumed {
        fs::OpenOptions::new().append(true).open(dest)
    } else {
        File::create(dest)
    }
    .map_err(|e| e.to_string())?;

    let mut buffer = [0u8; 8192];
    let mut last_percent = 0;
    loop {
        let n = response.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        file.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
        downloaded += n as u64;
        if total_size > 0 {
            let percent = (downloaded * 100 / total_size).min(100) as u8;
            if percent != last_percent {
                let downloaded_mb = downloaded as f64 / 1024.0 / 1024.0;
                let total_mb = total_size as f64 / 1024.0 / 1024.0;
                sender
                    .send(SetupMessage::Progress(format!(
                        "Downloading {} FS... {}% ({:.2} MB / {:.2} MB)",
                        config::FLAVOR_DISTRO,
                        percent,
                        downloaded_mb,
                        total_mb
                    )))
                    .unwrap_or(());
                last_percent = percent;
            }
        }
    }
    Ok(())
}

/// The published SHA-256 of the rootfs archive (`<archive>.sha256`), if there is one.
fn published_rootfs_sha256() -> Option<String> {
    let body = reqwest::blocking::get(format!("{ROOTFS_URL}.sha256"))
        .and_then(|it| it.error_for_status())
        .and_then(|it| it.text())
        .ok()?;
    guest::parse_sha256(&body)
}

fn file_sha256(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    std::io::copy(&mut File::open(path)?, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

fn setup_rootfs(options: &SetupOptions) -> StageOutput {
    let context = get_application_context();
    let temp_file = context.data_dir.join("rootfs.tar.xz");
    let fs_root = config::guest_root();
    let extracted_dir = context.data_dir.join(ROOTFS_DIR);
    let mpsc_sender = options.mpsc_sender.clone();

    // Only run if the fs_root is missing or empty
    let need_setup = fs_root.read_dir().map_or(true, |mut d| d.next().is_none());
    if !need_setup {
        return None;
    }

    Some(thread::spawn(move || {
        const MAX_ATTEMPTS: usize = 10;
        let distro = config::FLAVOR_DISTRO;
        let progress = |message: String| mpsc_sender.send(SetupMessage::Progress(message)).unwrap_or(());

        let mut attempt = 0;
        loop {
            attempt += 1;
            if attempt > MAX_ATTEMPTS {
                let error_message = format!(
                    "Failed to download the {distro} FS after {MAX_ATTEMPTS} attempts. Please check your net connection and try restarting the app."
                );
                mpsc_sender
                    .send(SetupMessage::Error(error_message.clone()))
                    .unwrap_or(());
                panic!("{}", error_message);
            }

            progress(format!("Downloading {distro} FS..."));
            if let Err(e) = download_rootfs(&temp_file, &mpsc_sender) {
                progress(format!("Download interrupted ({e}), resuming..."));
                thread::sleep(Duration::from_secs(2));
                continue;
            }

            match published_rootfs_sha256() {
                Some(expected) => {
                    progress(format!("Verifying {distro} FS..."));
                    if file_sha256(&temp_file).ok().as_deref() != Some(expected.as_str()) {
                        let _ = fs::remove_file(&temp_file);
                        progress("The download is corrupt, downloading it again...".to_string());
                        continue;
                    }
                }
                None => log::warn!("No checksum published for {ROOTFS_URL}, skipping verification"),
            }

            progress(format!("Extracting {distro} FS..."));

            // Ensure the extracted directory is clean
            let _ = fs::remove_dir_all(&extracted_dir);

            let tar_file = File::open(&temp_file).expect("Failed to open downloaded rootfs file");
            let mut archive = Archive::new(XzDecoder::new(tar_file));

            // Try to extract, if it fails, remove temp file and restart download
            if let Err(e) = archive.unpack(context.data_dir.clone()) {
                let _ = fs::remove_dir_all(&extracted_dir);
                let _ = fs::remove_file(&temp_file);
                progress(format!("Failed to extract the {distro} FS: {e}. Restarting download..."));
                continue;
            }
            break;
        }

        // Move the extracted files to the final destination
        fs::rename(&extracted_dir, fs_root)
            .expect("Failed to rename extracted files to final destination");

        // Fix DNS resolution symlink
        // Ubuntu and Debian ships /etc/resolv.conf as a symlink to systemd-resolved, which bypasses
        // PRoot's /etc/resolv.conf interception. We replace it with a regular file.
        let resolv_conf = fs_root.join("etc/resolv.conf");
        let _ = fs::remove_file(&resolv_conf);
        let _ = fs::write(&resolv_conf, "nameserver 8.8.8.8\nnameserver 1.1.1.1\n");

        // Clean up the temporary file
        fs::remove_file(&temp_file).expect("Failed to remove temporary file");
    }))
}

/// Writes a file into the guest, but only if its content changed.
fn write_guest_file(path: &str, contents: &str) {
    let path = config::guest_root().join(path.trim_start_matches('/'));
    if fs::read_to_string(&path).is_ok_and(|current| current == contents) {
        return;
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(&path, contents).unwrap_or_else(|e| panic!("Failed to write {}: {e}", path.display()));
}

/// Makes apt usable inside proot and adds Mozilla's apt repo, so Firefox comes from Mozilla
/// rather than from Debian's ESR build or Ubuntu's snap.
fn prepare_apt(_: &SetupOptions) -> StageOutput {
    let fs_root = config::guest_root();
    let ubuntu = config::FLAVOR_DISTRO.starts_with("Ubuntu");

    write_guest_file("etc/apt/apt.conf.d/99androlomiri", guest::apt_conf());
    write_guest_file("etc/dpkg/dpkg.cfg.d/99androlomiri", guest::dpkg_conf());
    write_executable(
        &fs_root.join(guest::INSTALL_RECOMMENDS_PATH.trim_start_matches('/')),
        guest::INSTALL_RECOMMENDS,
    );
    write_executable(
        &fs_root.join(guest::SYSUSERS_STANDIN_PATH.trim_start_matches('/')),
        guest::SYSUSERS_STANDIN,
    );
    write_executable(
        &fs_root.join(guest::TMPFILES_STANDIN_PATH.trim_start_matches('/')),
        guest::TMPFILES_STANDIN,
    );
    write_executable(&fs_root.join("usr/sbin/policy-rc.d"), guest::policy_rc_d());
    write_guest_file("etc/apt/sources.list.d/mozilla.sources", &guest::mozilla_sources());
    write_guest_file("etc/apt/preferences.d/mozilla", &guest::mozilla_preferences(ubuntu));

    if ubuntu {
        if let Ok(entries) = fs::read_dir(fs_root.join("etc/apt/sources.list.d")) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "sources") {
                    if let Ok(content) = fs::read_to_string(&path) {
                        let _ = fs::write(&path, guest::enable_universe(&content));
                    }
                }
            }
        }
    }

    let keyring = fs_root.join(guest::MOZILLA_KEYRING.trim_start_matches('/'));
    if keyring.exists() {
        return None;
    }
    Some(thread::spawn(move || {
        let key = reqwest::blocking::get(guest::MOZILLA_KEY_URL)
            .and_then(|it| it.error_for_status())
            .and_then(|it| it.bytes())
            .expect("Failed to download Mozilla's apt signing key");
        fs::create_dir_all(keyring.parent().expect("keyring has a parent"))
            .expect("Failed to create /etc/apt/keyrings");
        fs::write(&keyring, &key).expect("Failed to write Mozilla's apt signing key");
    }))
}

fn install_dependencies(options: &SetupOptions) -> StageOutput {
    let SetupOptions {
        mpsc_sender,
        android_app: _,
    } = options;

    let context = get_application_context();
    let CommandConfig {
        check,
        install,
        launch: _,
    } = context.local_config.command;

    let installed = move || {
        GuestProcess {
            command: check.clone(),
            user: None,
            log: None,
        }
        .run()
        .status
        .success()
    };

    if installed() {
        return None;
    }

    let mpsc_sender = mpsc_sender.clone();
    return Some(thread::spawn(move || {
        const MAX_INSTALL_ATTEMPTS: usize = 10;

        // Install dependencies until `check` succeeds.
        for attempt in 1..=MAX_INSTALL_ATTEMPTS {
            // An interrupted install leaves dpkg locks and half-configured packages behind, and
            // held PipeWire packages cannot be installed or upgraded along with the rest.
            let output = GuestProcess {
                command: format!(
                    "rm -f /var/lib/dpkg/lock* /var/lib/apt/lists/lock /var/cache/apt/archives/lock /{PIPEWIRE_HOLD_MARKER}; \
                     apt-mark unhold {} >/dev/null 2>&1; \
                     {}; \
                     {}; \
                     DEBIAN_FRONTEND=noninteractive dpkg --configure -a",
                    PIPEWIRE_GUEST_LOCK_PACKAGES.join(" "),
                    guest::divert_sysusers(),
                    guest::neutralize_stuck_postinsts("/var/lib/dpkg/info"),
                ),
                user: None,
                log: None,
            }
            .run();
            // Best effort: finishing a half-configured package can itself fail, and the install
            // below is what has to succeed (and is retried), not this tidy-up.
            if !output.status.success() {
                log::warn!(
                    "dpkg --configure -a failed before the install: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            let sender = mpsc_sender.clone();
            GuestProcess {
                command: install.clone(),
                user: None,
                log: Some(Arc::new(move |it| {
                    sender
                        .send(SetupMessage::Progress(it))
                        .expect("Failed to send log message");
                })),
            }
            .run();

            if installed() {
                return;
            }
            mpsc_sender
                .send(SetupMessage::Progress(format!(
                    "Retrying installation... (attempt {}/{})",
                    attempt, MAX_INSTALL_ATTEMPTS
                )))
                .expect("Failed to send dependency install progress");

            if attempt == MAX_INSTALL_ATTEMPTS {
                let error_message = format!(
                    "Failed to install desktop dependencies after {} attempts. Please check your net connection and try restarting the app.",
                    MAX_INSTALL_ATTEMPTS
                );
                mpsc_sender
                    .send(SetupMessage::Error(error_message.clone()))
                    .unwrap_or(());
                panic!("{}", error_message);
            }
        }
    }));
}

/// Holds the guest's PipeWire packages at the installed version: the Android-side PipeWire is
/// built against one release, and the guest has to keep speaking its protocol.
fn setup_pipewire_package_lock(_: &SetupOptions) -> StageOutput {
    let marker = config::guest_root().join(PIPEWIRE_HOLD_MARKER);
    let wanted = PIPEWIRE_GUEST_LOCK_PACKAGES.join(" ");
    if fs::read_to_string(&marker).is_ok_and(|current| current == wanted) {
        return None;
    }

    let output = GuestProcess {
        command: format!(
            "for p in {wanted}; do \
                dpkg-query -W -f='${{Status}}' \"$p\" 2>/dev/null | grep -q ' ok installed' && apt-mark hold \"$p\"; \
             done; true"
        ),
        user: None,
        log: None,
    }
    .run();
    if output.status.success() {
        if let Some(parent) = marker.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&marker, &wanted);
        log::info!("Held guest PipeWire packages: {wanted}");
    } else {
        log::warn!("Failed to hold guest PipeWire packages");
    }
    None
}

/// Unpacks a tar.xz asset of the APK into the guest root, unless `prefix` already holds this
/// build of it. Returns whether it unpacked anything.
fn unpack_guest_asset(options: &SetupOptions, asset_name: &str, prefix: &Path) -> bool {
    let c_name = CString::new(asset_name).expect("Invalid asset name");
    let Some(mut asset) = options.android_app.asset_manager().open(&c_name) else {
        return false;
    };
    let stamp_path = prefix.join(".asset");
    // Unpack again only when the APK carries a different build.
    let stamp = format!("{} {}", config::VERSION, asset.length());
    if fs::read_to_string(&stamp_path).is_ok_and(|current| current == stamp) {
        return false;
    }

    let mut bytes = Vec::with_capacity(asset.length());
    if let Err(error) = asset.read_to_end(&mut bytes) {
        log::warn!("Failed to read {asset_name}: {error}");
        return false;
    }
    let _ = fs::remove_dir_all(prefix);
    if let Err(error) = Archive::new(XzDecoder::new(bytes.as_slice())).unpack(config::guest_root()) {
        log::warn!("Failed to unpack {asset_name}: {error}");
        let _ = fs::remove_dir_all(prefix);
        return false;
    }
    let _ = fs::write(&stamp_path, stamp);
    true
}

/// The Lomiri Tweak Tool (`tweak-tool/`): its files, launcher and `.desktop` entry are all in
/// the asset, laid out as they land in the guest.
fn setup_tweak_tool(options: &SetupOptions) -> StageOutput {
    let prefix = config::guest_root().join("opt/lomiri-tweak-tool");
    if unpack_guest_asset(options, TWEAK_TOOL_ASSET, &prefix) {
        log::info!("Installed the Lomiri Tweak Tool from {TWEAK_TOOL_ASSET}");
    }
    None
}

/// Tells Lomiri what device it runs on, from the current display. Runs on every launch so that
/// a changed resolution, density or `[session] mode` is picked up.
fn setup_deviceinfo(options: &SetupOptions) -> StageOutput {
    let session = get_application_context().local_config.session;
    let density = density_dpi(&options.android_app);
    let (width, height) = screen_size_px(&options.android_app);
    let device_type = DeviceType::detect(&session.mode, width, height, density);
    write_guest_file(
        "etc/deviceinfo/devices/androlomiri.yaml",
        &guest::render_deviceinfo(&device_model(&options.android_app), device_type, density, session.grid_unit, width, height),
    );
    None
}

/// `androlomiri-session`, which the launch command runs (see `guest::session_script`).
fn setup_lomiri_session(_: &SetupOptions) -> StageOutput {
    let fs_root = config::guest_root();
    write_executable(&fs_root.join("usr/local/bin/androlomiri-session"), &guest::session_script());
    write_executable(
        &fs_root.join("usr/local/lib/androlomiri/session-inner"),
        &guest::session_inner_script(),
    );
    write_executable(
        &fs_root.join(guest::SYSTEMD_STANDIN_PATH.trim_start_matches('/')),
        guest::SYSTEMD_STANDIN,
    );
    write_guest_file(guest::SYSTEMD_ACTIVATION_PATH, &guest::systemd_activation_file());
    // Rewritten on every start, so a lightdm upgrade cannot bring the password prompt back.
    write_guest_file("etc/pam.d/lightdm", guest::pam_lightdm());
    // System Settings segfaults on start in its Battery plugin: there is no UPower here (no system
    // bus under proot), up_client_get_devices2() returns NULL and the plugin dereferences it. Hide
    // the page; removed on every start so a package upgrade cannot bring it back.
    let _ = fs::remove_file(fs_root.join("usr/share/lomiri-system-settings/battery.settings"));
    let shim = fs_root.join(guest::SHIM_PATH.trim_start_matches('/'));
    let _ = fs::remove_file(&shim); // A running session may still map the old file.
    write_executable(&shim, std::str::from_utf8(&[]).unwrap_or_default());
    fs::write(&shim, SHIM).expect("Failed to write libandrolomiri-shim.so");
    write_executable(
        &fs_root
            .join(guest::SESSION_HOOKS_DIR.trim_start_matches('/'))
            .join("no-sandbox-entries"),
        guest::NO_SANDBOX_HOOK,
    );

    // Lomiri's first-run wizard cannot work here (Debian has no `Lomiri.SystemSettings.Update`
    // module for it) and leaves the screen with only the wallpaper. Mark it as done, once.
    let username = get_application_context().local_config.user.username;
    let home = if username == "root" {
        fs_root.join("root")
    } else {
        fs_root.join(format!("home/{username}"))
    };
    let wizard_marker = home.join(".config/lomiri/wizard-has-run");
    if !wizard_marker.exists() {
        let _ = fs::create_dir_all(home.join(".config/lomiri"));
        let _ = fs::write(&wizard_marker, "");
    }
    None
}

pub fn setup(android_app: AndroidApp) -> PolarBearBackend {
    let (sender, receiver) = mpsc::channel();
    let progress = Arc::new(Mutex::new(0));

    if GuestProcess::is_supported(&android_app) {
        sender
            .send(SetupMessage::Progress(
                "✅ Your device is supported!".to_string(),
            ))
            .unwrap_or(());
    } else {
        log::info!("PRoot support check failed, showing Device Unsupported page");
        return PolarBearBackend::WebView(WebviewBackend {
            socket_port: 0,
            progress,
            error: ErrorVariant::Unsupported,
        });
    }

    let options = SetupOptions {
        android_app: android_app.clone(),
        mpsc_sender: sender.clone(),
    };

    let stages: Vec<SetupStage> = vec![
        Box::new(setup_rootfs),                 // Step 1. Download, verify and extract the rootfs
        Box::new(simulate_linux_sysdata_stage), // Step 2. Simulate Linux system data
        Box::new(setup_machine_id),             // Step 3. Seed /etc/machine-id for D-Bus clients
        Box::new(prepare_apt), // Step 4. Make apt work in proot and add Mozilla's Firefox repo
        Box::new(install_dependencies), // Step 5. Install Lomiri, Firefox and PipeWire
        Box::new(setup_pipewire_package_lock), // Step 6. Hold guest PipeWire packages for the Android-side PipeWire
        Box::new(setup_firefox_config),        // Step 7. Setup Firefox config
        Box::new(setup_fake_bwrap), // Step 8. Replace bwrap with a no-sandbox shim (Android has no user namespaces)
        Box::new(setup_guest_mesa), // Step 9. Unpack the Turnip/Zink GPU drivers on Qualcomm devices
        Box::new(setup_tweak_tool), // Step 10. Unpack the Lomiri Tweak Tool
        Box::new(setup_deviceinfo), // Step 11. Describe this device to Lomiri
        Box::new(setup_lomiri_session), // Step 12. Write androlomiri-session
        Box::new(fix_xkb_symlink),  // Step 13. Fix xkb symlink
    ];

    let handle_stage_error = |e: Box<dyn std::any::Any + Send>, sender: &Sender<SetupMessage>| {
        let error_msg = if let Some(e) = e.downcast_ref::<String>() {
            format!("Stage execution failed: {}", e)
        } else if let Some(e) = e.downcast_ref::<&str>() {
            format!("Stage execution failed: {}", e)
        } else {
            "Stage execution failed: Unknown error".to_string()
        };
        sender
            .send(SetupMessage::Error(error_msg.clone()))
            .unwrap_or(());
    };

    let fully_installed = 'outer: loop {
        for (i, stage) in stages.iter().enumerate() {
            if let Some(handle) = stage(&options) {
                let progress_clone = progress.clone();
                let sender_clone = sender.clone();
                thread::spawn(move || {
                    let progress = progress_clone;
                    let progress_value = ((i) as u16 * 100 / stages.len() as u16) as u16;
                    *progress.lock().unwrap() = progress_value;

                    // Wait for the current stage to finish
                    if let Err(e) = handle.join() {
                        handle_stage_error(e, &sender_clone);
                        return;
                    }

                    // Process the remaining stages in the same loop
                    for (j, next_stage) in stages.iter().enumerate().skip(i + 1) {
                        let progress_value = ((j) as u16 * 100 / stages.len() as u16) as u16;
                        *progress.lock().unwrap() = progress_value;
                        if let Some(next_handle) = next_stage(&options) {
                            if let Err(e) = next_handle.join() {
                                handle_stage_error(e, &sender_clone);
                                return;
                            }

                            // Increment progress and send it
                            let next_progress_value =
                                ((j + 1) as u16 * 100 / stages.len() as u16) as u16;
                            *progress.lock().unwrap() = next_progress_value;
                        }
                    }

                    // All stages are done, we need to replace the WebviewBackend with the WaylandBackend
                    // Or, easier, just restart the whole app
                    *progress.lock().unwrap() = 100;
                    sender_clone
                        .send(SetupMessage::Progress(
                            "Installation finished, please restart the app".to_string(),
                        ))
                        .expect("Failed to send installation finished message");
                });

                // Setup is still running in the background, but we need to return control
                // so that the main thread can continue to report progress to the user
                break 'outer false;
            }
        }

        // All stages were done previously, no need to wait for anything
        break 'outer true;
    };

    if fully_installed {
        PolarBearBackend::Wayland(WaylandBackend {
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
        })
    } else {
        PolarBearBackend::WebView(WebviewBackend::build(receiver, progress))
    }
}
