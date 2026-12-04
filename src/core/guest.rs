//! Text the setup writes into the guest, kept free of Android types so it can be unit tested on
//! the host.

use crate::core::config::{PIPEWIRE_GUEST_RUNTIME_DIR, PULSE_GUEST_SERVER};

/// Where the guest keeps the Mesa build that gives Qualcomm devices Turnip and Zink.
pub const GUEST_MESA_PREFIX: &str = "/opt/androlomiri-mesa";

/// Directory of executable hooks that `androlomiri-session` runs in the background before it
/// starts Lomiri. Lomiri normally gets its helper daemons from systemd user units, which proot
/// does not have; drop a script here to start one.
pub const SESSION_HOOKS_DIR: &str = "/etc/androlomiri/session.d";

/// `patches/guest-shim`: makes Mir survive the signals that proot delivers to its event loop, and
/// makes the shell honor `GRID_UNIT_PX`.
pub const SHIM_PATH: &str = "/usr/local/lib/androlomiri/libandrolomiri-shim.so";

/// `guest-tools/androlomiri-systemd`: answers the systemd calls lomiri-app-launch makes, so Lomiri
/// can start apps without a systemd to start them.
pub const SYSTEMD_STANDIN: &str = include_str!("../../guest-tools/androlomiri-systemd");
/// `guest-tools/androlomiri-install-recommends`: see `config::RECOMMENDS_MARKER`.
pub const INSTALL_RECOMMENDS: &str = include_str!("../../guest-tools/androlomiri-install-recommends");
pub const INSTALL_RECOMMENDS_PATH: &str =
    "/usr/local/lib/androlomiri/androlomiri-install-recommends";
/// `guest-tools/androlomiri-sysusers`: replaces the real `systemd-sysusers`, which cannot read its
/// snippets under proot, so postinsts that create system users stop failing.
pub const SYSUSERS_STANDIN: &str = include_str!("../../guest-tools/androlomiri-sysusers");
pub const SYSUSERS_STANDIN_PATH: &str = "/usr/local/lib/androlomiri/androlomiri-sysusers";
/// `guest-tools/androlomiri-tmpfiles`: the same for `systemd-tmpfiles --create`.
pub const TMPFILES_STANDIN: &str = include_str!("../../guest-tools/androlomiri-tmpfiles");
pub const TMPFILES_STANDIN_PATH: &str = "/usr/local/lib/androlomiri/androlomiri-tmpfiles";
/// Shell that puts the stand-in in place of `/usr/bin/systemd-sysusers`. A dpkg diversion keeps
/// package upgrades from putting the real one back.
pub fn divert_sysusers() -> String {
    let divert = |tool: &str, standin: &str| {
        format!(
            "[ -e /usr/bin/{tool} ] && ! dpkg-divert --list /usr/bin/{tool} | grep -q . && \\
                dpkg-divert --local --rename --divert /usr/bin/{tool}.real --add /usr/bin/{tool}; \\
             ln -sf {standin} /usr/bin/{tool}; ln -sf {standin} /bin/{tool} 2>/dev/null"
        )
    };
    format!(
        "{}; {}; true",
        divert("systemd-sysusers", SYSUSERS_STANDIN_PATH),
        divert("systemd-tmpfiles", TMPFILES_STANDIN_PATH)
    )
}

/// `guest-tools/androlomiri-no-sandbox-entries`, run as a session hook.
pub const NO_SANDBOX_HOOK: &str = include_str!("../../guest-tools/androlomiri-no-sandbox-entries");

pub const SYSTEMD_STANDIN_PATH: &str = "/usr/local/lib/androlomiri/androlomiri-systemd";
/// Where the stand-in keeps the per-app `cgroup.procs` files lomiri-app-launch reads.
pub const APP_CGROUP_ROOT: &str = "/tmp/androlomiri/cgroup";
/// Debian's own activation file for the same bus name starts a real systemd, which dies here.
/// `/usr/local/share` is searched before `/usr/share`, so this one wins.
pub const SYSTEMD_ACTIVATION_PATH: &str =
    "/usr/local/share/dbus-1/services/org.freedesktop.systemd1.service";

pub fn systemd_activation_file() -> String {
    format!(
        "[D-BUS Service]\nName=org.freedesktop.systemd1\nExec=/usr/bin/python3 -I {SYSTEMD_STANDIN_PATH}\n"
    )
}

pub const MOZILLA_KEYRING: &str = "/etc/apt/keyrings/packages.mozilla.org.asc";
pub const MOZILLA_KEY_URL: &str = "https://packages.mozilla.org/apt/repo-signing-key.gpg";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceType {
    Phone,
    Tablet,
    Desktop,
}

impl DeviceType {
    pub fn as_str(self) -> &'static str {
        match self {
            DeviceType::Phone => "phone",
            DeviceType::Tablet => "tablet",
            DeviceType::Desktop => "desktop",
        }
    }

    /// `mode` is the `[session] mode` setting: `phone`, `tablet`, `desktop`, or anything else for
    /// automatic detection from the smallest screen width (Android's 600dp tablet threshold).
    pub fn detect(mode: &str, width_px: i32, height_px: i32, density_dpi: i32) -> Self {
        match mode {
            "phone" => return DeviceType::Phone,
            "tablet" => return DeviceType::Tablet,
            "desktop" => return DeviceType::Desktop,
            _ => {}
        }
        let smallest_px = width_px.min(height_px).max(1) as f32;
        let smallest_dp = smallest_px * 160.0 / density_dpi.max(1) as f32;
        if smallest_dp < 600.0 {
            DeviceType::Phone
        } else {
            DeviceType::Tablet
        }
    }
}

/// Lomiri's grid unit in pixels: 8px at Android's 160dpi baseline, scaled with the density.
pub fn grid_unit_px(density_dpi: i32) -> i32 {
    ((density_dpi.max(160) as f32) / 160.0 * 8.0).round() as i32
}

/// The `/etc/deviceinfo/devices/androlomiri.yaml` for the device the app is running on.
pub fn render_deviceinfo(
    model: &str,
    device_type: DeviceType,
    density_dpi: i32,
    grid_unit_override: u32,
    width_px: i32,
    height_px: i32,
) -> String {
    let primary = if height_px >= width_px {
        "Portrait"
    } else {
        "Landscape"
    };
    // A YAML double-quoted scalar: escape the two characters that can end or break it.
    let name = model.replace('\\', "\\\\").replace('"', "\\\"");
    // The file maps a device name to its settings; `Names` lists the names it answers to, and
    // `DEVICEINFO_DEVICE_NAME` (see `session_script`) selects it. A flat file crashes Lomiri.
    format!(
        "# Written by AndroLomiri on every launch, edits are overwritten. Change the device type\n\
         # in the [session] section of /etc/androlomiri/androlomiri.toml instead.\n\
         androlomiri:\n  \
         Names:\n    - androlomiri\n  \
         PrettyName: \"{name}\"\n  \
         DeviceType: {}\n  \
         GridUnit: {}\n  \
         PrimaryOrientation: {primary}\n  \
         SupportedOrientations:\n    - Portrait\n    - Landscape\n    - InvertedPortrait\n    - InvertedLandscape\n",
        device_type.as_str(),
        if grid_unit_override > 0 {
            grid_unit_override as i32
        } else {
            grid_unit_px(density_dpi)
        },
    )
}

/// `/usr/local/bin/androlomiri-session`: the guest side of the launch command.
///
/// Lomiri is a Mir compositor, so it runs nested: its Wayland platform draws into the Android
/// app's compositor (`wayland-0`) as one fullscreen window, and Lomiri serves its own apps on
/// `lomiri-0`.
///
/// Verified against Mir 2.20 on Debian Trixie: it has no `MIR_SERVER_WAYLAND_SOCKET_NAME` option
/// (setting it aborts startup with "unrecognised option").
pub fn session_script() -> String {
    format!(
        r#"#!/bin/sh
# AndroLomiri session. Options: --no-sound, --no-gpu. Anything else is passed to Lomiri.
# Trace every command into the app's log while the session is being brought up.
set -x
sound=1 gpu=1
n=$#
while [ "$n" -gt 0 ]; do
    arg=$1; shift; n=$((n - 1))
    case "$arg" in
        --no-sound) sound=0 ;;
        --no-gpu) gpu=0 ;;
        *) set -- "$@" "$arg" ;;
    esac
done

export XDG_RUNTIME_DIR="${{XDG_RUNTIME_DIR:-{runtime}}}"
# Session buses from earlier runs leave their sockets behind.
find "$XDG_RUNTIME_DIR" -maxdepth 1 -name 'dbus-??????????' -type s -delete 2>/dev/null
export PIPEWIRE_RUNTIME_DIR={runtime}
[ "$sound" = 1 ] && export PULSE_SERVER={pulse}
export ANDROLOMIRI_GPU=$gpu

export DEVICEINFO_DEVICE_NAME=androlomiri
export XDG_CURRENT_DESKTOP=Lomiri XDG_SESSION_DESKTOP=lomiri XDG_SESSION_TYPE=wayland
export MIR_SERVER_PLATFORM_DISPLAY_LIBS=mir:wayland
# Mir takes its own socket name from WAYLAND_DISPLAY, so the app's compositor (the host) has to
# be passed separately, or Lomiri fails on the host's socket lock.
export MIR_SERVER_WAYLAND_HOST="${{WAYLAND_DISPLAY:-wayland-0}}"
export WAYLAND_DISPLAY=lomiri-0
# A Lomiri that died leaves its socket behind. The on-screen keyboard waits for that file to exist
# (see session-inner), so a stale one sends it to a compositor that is not listening yet, and Qt
# aborts with "Failed to create wl_display (Connection refused)".
rm -f "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY.lock"
# Everything in the UI is sized in grid units. The shim (see SHIM_PATH) makes the shell honor this
# value; apps started by Lomiri get it, and the DPI to match, through the bus (see session-inner).
grid_unit=$(sed -n 's/^ *GridUnit: *//p' /etc/deviceinfo/devices/androlomiri.yaml 2>/dev/null | head -n 1)
if [ -n "$grid_unit" ]; then
    export GRID_UNIT_PX=$grid_unit
    export QT_WAYLAND_FORCE_DPI=$((12 * grid_unit))
fi
# Same as the distro's lomiri-session: touch events must reach the shell unthrottled, and Qt must
# not apply its own automatic scaling on top of the grid unit.
export QML_NO_TOUCH_COMPRESSION=1 QT_AUTO_SCREEN_SCALE_FACTOR=0
export UITK_ICON_THEME=suru
# lomiri-app-launch reads each app's process list from here (see SYSTEMD_STANDIN).
export LOMIRI_APP_LAUNCH_SYSTEMD_CGROUP_ROOT={cgroups}
# The Terminal app starts the shell named by "$SHELL" literally, and the guest launcher gives
# everything a clean environment, so without this it has no shell to start.
export SHELL="${{SHELL:-/bin/bash}}"
# The on-screen keyboard: apps reach maliit-server over D-Bus (see session-inner), as in the
# distro's own lomiri-session.
export QT_IM_MODULE=maliit MALIIT_FORCE_DBUS_CONNECTION=1
# Electron adds --no-sandbox when this is set; Android has no user namespaces for it to use.
export ELECTRON_DISABLE_SANDBOX=1

# GPU acceleration on Qualcomm devices (Turnip and Zink), when the GPU is supported.
[ -r {mesa}/env.sh ] && . {mesa}/env.sh

# Lomiri expects a session bus and a per-user systemd, which proot lacks, so give it a fresh bus
# and start its helpers from {hooks}.
exec dbus-run-session -- /usr/local/lib/androlomiri/session-inner "$@"
"#,
        runtime = PIPEWIRE_GUEST_RUNTIME_DIR,
        pulse = PULSE_GUEST_SERVER,
        mesa = GUEST_MESA_PREFIX,
        hooks = SESSION_HOOKS_DIR,
        cgroups = APP_CGROUP_ROOT,
    )
}

/// `/usr/local/lib/androlomiri/session-inner`: runs inside the session bus.
pub fn session_inner_script() -> String {
    format!(
        r#"#!/bin/sh
set -x
# Lomiri starts apps through D-Bus activation, which does not inherit this environment.
dbus-update-activation-environment GRID_UNIT_PX QT_WAYLAND_FORCE_DPI QT_AUTO_SCREEN_SCALE_FACTOR \
    UITK_ICON_THEME ELECTRON_DISABLE_SANDBOX PULSE_SERVER PIPEWIRE_RUNTIME_DIR SHELL \
    QT_IM_MODULE MALIIT_FORCE_DBUS_CONNECTION WAYLAND_DISPLAY XDG_RUNTIME_DIR \
    XDG_CURRENT_DESKTOP XDG_SESSION_DESKTOP XDG_SESSION_TYPE
# Mir reports the phone's keyboard as a keyboard device, so Lomiri believes a physical one is
# attached and hides its on-screen keyboard. Debian default-settings may reset this key, so migrate
# the default once after the settings package is installed. The Tweak Tool can change it afterward.
osk_marker="$HOME/.config/androlomiri/osk-default-v2"
if [ ! -e "$osk_marker" ]; then
    gsettings set com.lomiri.Shell always-show-osk true &&
        {{ mkdir -p "$(dirname "$osk_marker")"; : > "$osk_marker"; }}
fi
# The on-screen keyboard is a Wayland client of Lomiri, so it has to wait for Lomiri's socket. On a
# real system a systemd unit starts it; here a loop does, and starts it again if it ever exits.
(
    while [ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]; do sleep 1; done
    while true; do
        env QT_QPA_PLATFORM=wayland LD_PRELOAD={shim} maliit-server
        sleep 2
    done
) &
for hook in {hooks}/*; do
    [ -x "$hook" ] && "$hook" &
done
# One user and no AccountsService, so skip the greeter. Later arguments override this.
# Mir aborts when a signal interrupts its event wait, which proot makes common: retry those waits.
exec env LD_PRELOAD={shim} lomiri --mode=full-shell "$@"
"#,
        hooks = SESSION_HOOKS_DIR,
        shim = SHIM_PATH,
    )
}

/// The hash from a `sha256sum`-style file: `<64 hex digits>  <file name>`.
pub fn parse_sha256(body: &str) -> Option<String> {
    let hash = body.split_whitespace().next()?.to_ascii_lowercase();
    (hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())).then_some(hash)
}

/// Packages whose post-install script cannot run under proot, and which have nothing to do in a
/// guest without systemd. systemd 262's script calls tools (`systemd-machine-id-setup`,
/// `systemd-sysusers`) that fail with "Protocol driver not attached" on a syscall proot cannot
/// emulate, which leaves dpkg unable to finish and every retry failing the same way.
pub const BROKEN_POSTINST_PACKAGES: &[&str] = &["systemd"];

/// Shell for the installer's retry step: if a package in `BROKEN_POSTINST_PACKAGES` is stuck
/// unpacked or half-configured, make its post-install script a no-op so dpkg can finish. A package
/// that configured fine keeps its real script.
pub fn neutralize_stuck_postinsts(info_dir: &str) -> String {
    format!(
        "for pkg in {}; do \
            case \"$(dpkg-query -W -f='${{Status}}' \"$pkg\" 2>/dev/null)\" in \
                *half-configured*|*unpacked*|*half-installed*) \
                    [ -f {info_dir}/\"$pkg\".postinst ] && printf '#!/bin/sh\\nexit 0\\n' > {info_dir}/\"$pkg\".postinst ;; \
            esac; \
        done",
        BROKEN_POSTINST_PACKAGES.join(" ")
    )
}

/// `/etc/pam.d/lightdm`: the PAM service Lomiri's integrated greeter authenticates against.
///
/// The guest has one user and no password: root's is locked (`*`). The stock file includes
/// `common-auth`, so `pam_unix` asks the greeter for a password through PAM's conversation
/// callback, and Lomiri segfaults in Qt while queueing that prompt (`QObject::connect: Cannot queue
/// arguments of type 'QLightDM::Greeter::MessageType'`, then Mir's "Fatal signal received"), a few
/// seconds into the session. Nobody could answer the prompt anyway, so authentication just succeeds.
/// Only this service changes; `su`, `login` and the rest keep `common-auth`.
pub fn pam_lightdm() -> &'static str {
    "# Written by AndroLomiri: the guest has a single passwordless user, so there is nothing to ask.\n\
     auth     required pam_permit.so\n\
     account  required pam_permit.so\n\
     password required pam_deny.so\n\
     session  required pam_permit.so\n"
}

/// `/etc/apt/apt.conf.d/99androlomiri`
pub fn apt_conf() -> &'static str {
    r#"// Written by AndroLomiri
// proot cannot switch to the _apt user for downloads.
APT::Sandbox::User "root";
APT::Install-Recommends "true";
Acquire::Retries "5";
Dpkg::Options { "--force-confdef"; "--force-confold"; };
"#
}

/// `/etc/dpkg/dpkg.cfg.d/99androlomiri`: skip documentation, which is most of what apt unpacks
/// that nobody reads on a phone. Copyright files stay.
pub fn dpkg_conf() -> &'static str {
    "# Written by AndroLomiri\n\
     path-exclude=/usr/share/doc/*\n\
     path-include=/usr/share/doc/*/copyright\n\
     path-exclude=/usr/share/man/*\n\
     path-exclude=/usr/share/info/*\n"
}

/// `/usr/sbin/policy-rc.d`: exit 101 tells dpkg not to start services from maintainer scripts,
/// which would fail without an init system.
pub fn policy_rc_d() -> &'static str {
    "#!/bin/sh\nexit 101\n"
}

/// `/etc/apt/sources.list.d/mozilla.sources`
pub fn mozilla_sources() -> String {
    format!(
        "Types: deb\nURIs: https://packages.mozilla.org/apt\nSuites: mozilla\nComponents: main\nSigned-By: {MOZILLA_KEYRING}\n"
    )
}

/// `/etc/apt/preferences.d/mozilla`: Mozilla's Firefox wins over the distro's. On Ubuntu the
/// distro's `firefox` is a snap installer that cannot work here, so it is blocked outright.
pub fn mozilla_preferences(ubuntu: bool) -> String {
    let mut out = String::from(
        "Package: *\nPin: origin packages.mozilla.org\nPin-Priority: 1000\n",
    );
    if ubuntu {
        out.push_str("\nPackage: firefox*\nPin: release o=Ubuntu\nPin-Priority: -1\n");
    }
    out
}

/// Ubuntu ships Lomiri in `universe`, which a minimal rootfs may not enable. Adds it to every
/// `Components:` line of a deb822 sources file that has `main` but not `universe`.
pub fn enable_universe(sources: &str) -> String {
    let mut out: Vec<String> = sources
        .lines()
        .map(|line| {
            let Some(components) = line.strip_prefix("Components:") else {
                return line.to_string();
            };
            let words: Vec<&str> = components.split_whitespace().collect();
            if words.contains(&"main") && !words.contains(&"universe") {
                format!("{line} universe")
            } else {
                line.to_string()
            }
        })
        .collect();
    if sources.ends_with('\n') {
        out.push(String::new());
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_phone_and_tablet_from_smallest_width() {
        // 1080x2400 at 420dpi is ~411dp wide, a phone.
        assert_eq!(DeviceType::detect("auto", 1080, 2400, 420), DeviceType::Phone);
        // 1600x2560 at 320dpi is 800dp wide, a tablet.
        assert_eq!(DeviceType::detect("auto", 2560, 1600, 320), DeviceType::Tablet);
    }

    #[test]
    fn mode_overrides_detection() {
        assert_eq!(DeviceType::detect("desktop", 1080, 2400, 420), DeviceType::Desktop);
        assert_eq!(DeviceType::detect("phone", 2560, 1600, 320), DeviceType::Phone);
    }

    #[test]
    fn grid_unit_scales_with_density() {
        assert_eq!(grid_unit_px(160), 8);
        assert_eq!(grid_unit_px(420), 21);
        assert_eq!(grid_unit_px(0), 8);
    }

    #[test]
    fn a_chosen_grid_unit_beats_the_density() {
        let yaml = render_deviceinfo("Phone", DeviceType::Phone, 420, 30, 1080, 2400);
        assert!(yaml.contains("  GridUnit: 30\n"));
    }

    #[test]
    fn deviceinfo_describes_the_device() {
        let yaml = render_deviceinfo("Pixel \"7\"", DeviceType::Phone, 420, 0, 1080, 2400);
        assert!(yaml.contains("androlomiri:\n  Names:\n    - androlomiri\n"));
        assert!(yaml.contains("  PrettyName: \"Pixel \\\"7\\\"\"\n"));
        assert!(yaml.contains("  DeviceType: phone\n"));
        assert!(yaml.contains("  GridUnit: 21\n"));
        assert!(yaml.contains("  PrimaryOrientation: Portrait\n"));
        let landscape = render_deviceinfo("Tab", DeviceType::Tablet, 320, 0, 2560, 1600);
        assert!(landscape.contains("  PrimaryOrientation: Landscape\n"));
    }

    #[test]
    fn session_script_wires_nested_mir() {
        let script = session_script();
        assert!(script.starts_with("#!/bin/sh\n"));
        assert!(script.contains("MIR_SERVER_PLATFORM_DISPLAY_LIBS=mir:wayland"));
        assert!(script.contains("MIR_SERVER_WAYLAND_HOST="));
        assert!(script.contains("export WAYLAND_DISPLAY=lomiri-0"));
        assert!(!script.contains("MIR_SERVER_WAYLAND_SOCKET_NAME"));
        assert!(session_inner_script().contains("lomiri --mode=full-shell"));
        assert!(session_inner_script().contains("gsettings set com.lomiri.Shell always-show-osk true"));
        assert!(session_inner_script().contains("env QT_QPA_PLATFORM=wayland LD_PRELOAD=/usr/local/lib/androlomiri/libandrolomiri-shim.so maliit-server"));
        assert!(session_inner_script().contains("LD_PRELOAD=/usr/local/lib/androlomiri/libandrolomiri-shim.so"));
        assert!(script.contains("DEVICEINFO_DEVICE_NAME=androlomiri"));
        assert!(script.contains("dbus-run-session"));
        assert!(script.contains("export GRID_UNIT_PX=$grid_unit"));
        assert!(script.contains("QML_NO_TOUCH_COMPRESSION=1"));
        assert!(script.contains("export SHELL=\"${SHELL:-/bin/bash}\""));
        assert!(script.contains("QT_IM_MODULE=maliit MALIIT_FORCE_DBUS_CONNECTION=1"));
        assert!(script.contains("PULSE_SERVER=unix:/tmp/pulse/native"));
    }

    #[test]
    fn a_stuck_package_gets_a_no_op_postinst_and_a_configured_one_keeps_its_own() {
        use std::process::Command;
        let dir = std::env::temp_dir().join(format!("androlomiri-postinst-{}", std::process::id()));
        let bin = dir.join("bin");
        let info = dir.join("info");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&info).unwrap();
        // A fake dpkg-query that reports the status named in $STATUS.
        std::fs::write(bin.join("dpkg-query"), "#!/bin/sh\nprintf '%s' \"$STATUS\"\n").unwrap();
        std::fs::set_permissions(bin.join("dpkg-query"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let script = neutralize_stuck_postinsts(info.to_str().unwrap());
        let run = |status: &str| {
            std::fs::write(info.join("systemd.postinst"), "REAL").unwrap();
            let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
            let ok = Command::new("sh").arg("-c").arg(&script).env("PATH", path).env("STATUS", status).status().unwrap();
            assert!(ok.success());
            std::fs::read_to_string(info.join("systemd.postinst")).unwrap()
        };
        assert_eq!(run("install ok half-configured"), "#!/bin/sh\nexit 0\n");
        assert_eq!(run("install ok unpacked"), "#!/bin/sh\nexit 0\n");
        assert_eq!(run("install ok installed"), "REAL");
        assert_eq!(run(""), "REAL");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recommends_are_installed_and_the_helper_ships() {
        assert!(apt_conf().contains("APT::Install-Recommends \"true\";"));
        assert!(INSTALL_RECOMMENDS.starts_with("#!/usr/bin/python3"));
        assert!(INSTALL_RECOMMENDS.contains(crate::core::config::RECOMMENDS_MARKER));
    }

    #[test]
    fn systemd_is_replaced_by_the_stand_in() {
        let activation = systemd_activation_file();
        assert!(activation.contains("Name=org.freedesktop.systemd1\n"));
        assert!(activation.contains(&format!("Exec=/usr/bin/python3 -I {SYSTEMD_STANDIN_PATH}\n")));
        assert!(SYSTEMD_STANDIN.starts_with("#!/usr/bin/python3"));
        assert!(session_script().contains("LOMIRI_APP_LAUNCH_SYSTEMD_CGROUP_ROOT=/tmp/androlomiri/cgroup"));
    }

    #[test]
    fn parses_sha256sum_files() {
        let hash = "A".repeat(64);
        assert_eq!(parse_sha256(&format!("{hash}  rootfs.tar.xz\n")), Some("a".repeat(64)));
        assert_eq!(parse_sha256("<html>not found</html>"), None);
        assert_eq!(parse_sha256(""), None);
    }

    #[test]
    fn universe_is_added_once() {
        let sources = "Types: deb\nComponents: main restricted\nSuites: resolute\n";
        let once = enable_universe(sources);
        assert_eq!(once, "Types: deb\nComponents: main restricted universe\nSuites: resolute\n");
        assert_eq!(enable_universe(&once), once);
    }

    #[test]
    fn ubuntu_blocks_the_snap_firefox() {
        assert!(mozilla_preferences(true).contains("Pin-Priority: -1"));
        assert!(!mozilla_preferences(false).contains("Pin-Priority: -1"));
    }
}
