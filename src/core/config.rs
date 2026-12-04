use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

// The distro this APK was built for, chosen by `ANDROLOMIRI_FLAVOR` (see `flavors/` and `build.rs`).
pub const FLAVOR_ID: &str = env!("FLAVOR_ID");
/// Human-readable distro name, e.g. "Debian Trixie".
pub const FLAVOR_DISTRO: &str = env!("FLAVOR_DISTRO");
pub const ROOTFS_URL: &str = env!("FLAVOR_ROOTFS_URL");
/// The single top-level directory inside the rootfs archive.
pub const ROOTFS_DIR: &str = env!("FLAVOR_ROOTFS_DIR");

static GUEST_ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Where the guest rootfs lives. Derived from the app's files dir so that each flavor, which has
/// its own package name, keeps its own rootfs. Set once by `ApplicationContext::build`.
pub fn set_guest_root(data_dir: &Path) {
    let _ = GUEST_ROOT.set(data_dir.join("rootfs"));
}

#[cfg(not(test))]
pub fn guest_root() -> &'static Path {
    GUEST_ROOT.get().expect("guest root is not set; ApplicationContext::build must run first")
}
#[cfg(test)]
pub fn guest_root() -> &'static Path {
    Path::new("/data/local/tmp/rootfs")
}

/// Project homepage, also the online documentation entry point.
pub const DOCS_HOME_URL: &str = "https://androlomiri.sollium.net/";

pub const WAYLAND_SOCKET_NAME: &str = "wayland-0";

pub const MAX_PANEL_LOG_ENTRIES: usize = 100;

/// Crash reporting is off until AndroLomiri has its own Sentry project. An empty DSN disables it.
pub const SENTRY_DSN: &str = "";

/// PipeWire runtime path as seen from inside the proot guest.
pub const PIPEWIRE_GUEST_RUNTIME_DIR: &str = "/tmp";

/// PipeWire-Pulse socket as seen from inside the proot guest.
pub const PULSE_GUEST_SERVER: &str = "unix:/tmp/pulse/native";

/// Make sure the config keys are all lowercase, and config values are single-line. Use \n for multi-line config values if needed
/// If a key exists multiple time, the first entry is applied
/// If a `try_` config exsists multiple time, the last entry is applied
/// But in general, it is **invalid** to have duplicated config keys inside a TOML file
pub const CONFIG_FILE: &str = "/etc/androlomiri/androlomiri.toml";

#[derive(Debug, Serialize, Deserialize, Default, Clone)]
pub struct LocalConfig {
    #[serde(default)]
    pub user: UserConfig,

    /// What happens if we don't assign this `#[serde(default)]` attribute?
    /// The answer: If the user omits the `[command]` group, the WHOLE config fails to parse
    /// => The default `[user]` group is applied (with `username=root`) even if the `[user]` settings are completely valid.
    /// => So make sure that every config group has a `#[serde(default)]` attribute to avoid invalid sections breaking unrelated parts of the config.
    #[serde(default)]
    pub command: CommandConfig,

    #[serde(default)]
    pub session: SessionConfig,

    /// The Android keyboard types into the desktop instead of the desktop's own. Upstream's guest
    /// relay for it is Squeekboard-specific, so it stays off: Lomiri uses Maliit.
    #[serde(default)]
    pub android_keyboard: bool,
}

/// How the Lomiri session is started.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct SessionConfig {
    /// Forward guest audio to the Android PipeWire/AAudio sink.
    #[serde(default = "default_true")]
    pub sound: bool,
    /// Use Turnip/Zink on supported Qualcomm GPUs instead of software rendering.
    #[serde(default = "default_true")]
    pub gpu: bool,
    /// `auto`, `phone`, `tablet` or `desktop`: the DeviceType Lomiri is told it runs on.
    #[serde(default = "default_mode")]
    pub mode: String,
    /// Lomiri's grid unit in pixels, which sets how large the whole UI is. 0 derives it from the
    /// screen density.
    #[serde(default)]
    pub grid_unit: u32,
}

fn default_true() -> bool {
    true
}

fn default_mode() -> String {
    "auto".to_string()
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            sound: true,
            gpu: true,
            mode: default_mode(),
            grid_unit: 0,
        }
    }
}

impl SessionConfig {
    /// Command line options for `androlomiri-session`. `mode` is not one of them: it ends up in
    /// the DeviceInfo file instead.
    pub fn args(&self) -> String {
        let mut args = Vec::new();
        if !self.sound {
            args.push("--no-sound");
        }
        if !self.gpu {
            args.push("--no-gpu");
        }
        args.join(" ")
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct UserConfig {
    pub username: String,
}

impl Default for UserConfig {
    fn default() -> Self {
        Self {
            username: "root".to_string(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct CommandConfig {
    #[serde(default = "default_check")]
    pub check: String,
    #[serde(default = "default_install")]
    pub install: String,
    #[serde(default = "default_launch")]
    pub launch: String,
}

/// Packages whose presence means the desktop is installed. The install command below also pulls
/// in their dependencies, so checking these is enough.
const DESKTOP_PACKAGES: &[&str] = &[
    "lomiri",
    "lomiri-desktop-session",
    "mir-platform-graphics-wayland",
    "lomiri-keyboard-english",
    "lomiri-keyboard-emoji",
    "firefox",
    "pipewire",
    "pipewire-pulse",
    "pipewire-alsa",
    "wireplumber",
    "python3-pyqt5",
    "python3-pyqt5.qtquick",
    "qml-module-lomiri-components",
    "xwayland",
    "qtwayland5",
    "fonts-noto-core",
    "lomiri-terminal-app",
];

/// Debian's artwork and theme. Ubuntu has its own.
const DEBIAN_ONLY_PACKAGES: &[&str] = &[
    "desktop-base",
    "debian-lomiri-default-settings",
];

fn desktop_packages() -> Vec<&'static str> {
    let mut packages = DESKTOP_PACKAGES.to_vec();
    if FLAVOR_DISTRO.starts_with("Debian") {
        packages.extend(DEBIAN_ONLY_PACKAGES);
    }
    packages
}

/// Written by `androlomiri-install-recommends` once every recommended package is in. apt only
/// installs recommends for packages it is installing, so packages that were already there (from the
/// rootfs or an earlier version of the app) need the helper, and this marker says it has run.
pub const RECOMMENDS_MARKER: &str = "/var/lib/androlomiri/recommends-installed";

fn default_check() -> String {
    desktop_packages()
        .iter()
        .map(|package| {
            format!("dpkg-query -W -f='${{Status}}' {package} | grep -q ' ok installed'")
        })
        .chain([format!("test -e {RECOMMENDS_MARKER}")])
        .collect::<Vec<_>>()
        .join(" && ")
}

fn default_install() -> String {
    format!(
        "apt-get update && DEBIAN_FRONTEND=noninteractive apt-get -y install python3 && {} && \
         DEBIAN_FRONTEND=noninteractive stdbuf -oL apt-get -y install {} && /usr/bin/python3 {}",
        crate::core::guest::divert_sysusers(),
        desktop_packages().join(" "),
        crate::core::guest::INSTALL_RECOMMENDS_PATH,
    )
}

/// `{session_args}` is replaced with the arguments built from the `[session]` section.
fn default_launch() -> String {
    "/usr/local/bin/androlomiri-session {session_args} 2>&1".to_string()
}

impl Default for CommandConfig {
    fn default() -> Self {
        Self {
            check: default_check(),
            install: default_install(),
            launch: default_launch(),
        }
    }
}

/// This function does 2 major tasks:
/// - Read config from `CONFIG_FILE`, and override configs with their `try_*` versions, and return the configs line by line
/// - Write back to the config file, with `try_*` configs commented out
///
/// **Important**: As each call to this function will comment out the `try_*` config, it is **non-idempotent**.
fn process_config_file(full_config_path: String) -> Vec<String> {
    let mut write_back_lines: Vec<String> = vec![];
    let mut effective_config: Vec<String> = vec![];

    if let Ok(content) = fs::read_to_string(&full_config_path) {
        for line in content.lines() {
            let trimmed = line.trim();

            if let Some((key, value)) = trimmed.split_once('=') {
                let key = key.trim();
                let value = value.trim();

                if key.starts_with("try_") {
                    // Comment out the `try_*` configs
                    write_back_lines.push(format!("# {}", trimmed));

                    // Prefer the `try_*` configs
                    let actual_key = key.trim_start_matches("try_");
                    if let Some(line_index) = effective_config
                        .iter()
                        .position(|line| line.starts_with(&format!("{}=", actual_key)))
                    {
                        // Config exists, overriding
                        effective_config[line_index] = format!("{}={}", actual_key, value);
                    } else {
                        // Config does not exist, appending
                        effective_config.push(format!("{}={}", actual_key, value));
                        // Make sure there are no spaces around = so that the check existing key logic works
                    }
                } else {
                    // Keep the config as is
                    write_back_lines.push(trimmed.to_string());

                    if effective_config
                        .iter()
                        .any(|line| line.starts_with(&format!("{}=", key)))
                    {
                        // If already overridden by try_ version, skip inserting
                    } else {
                        // Config does not exist, appending
                        effective_config.push(format!("{}={}", key, value)); // Make sure there are no spaces around = so that the check existing key logic works
                    }
                }
            } else {
                // Keep the line as is
                write_back_lines.push(trimmed.to_string());
                effective_config.push(trimmed.to_string());
            }
        }

        // Rewrite config with try_* lines commented out
        let _ = OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&full_config_path)
            .and_then(|mut file| {
                for line in &write_back_lines {
                    writeln!(file, "{}", line)?;
                }
                Ok(())
            });
    }

    // Convert effective config back to lines
    effective_config
}

pub fn parse_config(full_config_path: String) -> LocalConfig {
    let lines = process_config_file(full_config_path);
    let content = lines.join("\n");
    if let Ok(config) = toml::from_str::<LocalConfig>(&content) {
        return config;
    }
    // Config malformed, use the default config and the user can modify it again
    let default_config = LocalConfig::default();
    default_config
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn with_config_file(content: &str, f: impl Fn(String)) -> () {
        let dir = tempdir().unwrap();
        let base_dir = dir.path().to_str().unwrap();
        let path = format!("{}/etc/androlomiri", base_dir);
        fs::create_dir_all(&path).unwrap();
        let file_path = format!("{}/androlomiri.toml", path);
        fs::write(&file_path, content).unwrap();
        f(file_path)
    }

    #[test]
    fn should_handle_configs_without_try() {
        with_config_file(
            r#"
                [user]
                username = "alice"

                [command]
                check = "check-cmd"
                install = "install-cmd"
                launch = "launch-cmd"
            "#,
            |full_config_path| {
                let config = parse_config(full_config_path);
                assert_eq!(config.user.username, "alice");
                assert_eq!(config.command.check, "check-cmd");
                assert_eq!(config.command.install, "install-cmd");
                assert_eq!(config.command.launch, "launch-cmd");
            },
        );
    }

    #[test]
    fn session_options_become_arguments() {
        assert_eq!(SessionConfig::default().args(), "");
        let session = SessionConfig {
            sound: false,
            gpu: false,
            mode: "desktop".into(),
            grid_unit: 0,
        };
        assert_eq!(session.args(), "--no-sound --no-gpu");
    }

    #[test]
    fn session_section_is_optional() {
        with_config_file("[user]\nusername = \"alice\"\n", |full_config_path| {
            let config = parse_config(full_config_path);
            assert!(config.session.sound && config.session.gpu);
            assert_eq!(config.session.mode, "auto");
            assert_eq!(config.session.grid_unit, 0);
        });
    }

    #[test]
    fn default_commands_cover_the_desktop() {
        let config = CommandConfig::default();
        assert!(config.check.contains("lomiri-desktop-session"));
        assert!(config.check.contains("qtwayland5"));
        assert!(config.install.contains("lomiri-keyboard-english"));
        // Recommends of packages that were already installed come from the helper, and the check
        // keeps asking for it until it has run.
        assert!(config.install.contains("/usr/local/lib/androlomiri/androlomiri-install-recommends"));
        assert!(config.check.contains("test -e /var/lib/androlomiri/recommends-installed"));
        assert!(config.install.contains("qtwayland5"));
        // dpkg reports held packages (the PipeWire ones) as `hold ok installed`.
        assert!(config.check.contains("grep -q ' ok installed'"));
        assert!(config.install.starts_with("apt-get update"));
        assert!(config.launch.contains("androlomiri-session {session_args}"));
    }

    #[test]
    fn should_handle_configs_with_try() {
        with_config_file(
            r#"
                [user]
                username = "root"
                try_username = "testuser"

                [command]
                check = "check-cmd"
                try_check = "try-check"
                install = "install-cmd"
                launch = "launch-cmd"
            "#,
            |full_config_path| {
                let config = parse_config(full_config_path);
                assert_eq!(config.user.username, "testuser");
                assert_eq!(config.command.check, "try-check");
                assert_eq!(config.command.install, "install-cmd")
            },
        );
    }

    #[test]
    fn should_comment_out_try_configs() {
        with_config_file(
            r#"
                username = "root"
                try_username = "commented"

                check = "normal"
                try_check = "try"
            "#,
            |full_config_path| {
                let _ = parse_config(full_config_path.clone()); // This triggers rewriting the config file
                let content = fs::read_to_string(full_config_path).unwrap();

                assert!(
                    content.contains("# try_username = \"commented\""),
                    "❌ `try_username` is not commented out after being applied"
                );
                assert!(
                    content.contains("# try_check = \"try\""),
                    "❌ `try_check` is not commented out after being  applied"
                );
            },
        );
    }
}
