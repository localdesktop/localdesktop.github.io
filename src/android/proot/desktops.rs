//! The desktops to choose from.

use crate::core::config::arch_fs_root;
use serde::Serialize;
use std::{fs, io, path::Path};

#[derive(Serialize)]
pub struct Desktop {
    pub id: &'static str,
    pub name: &'static str,
    /// What it needs besides the packages of all desktops.
    #[serde(skip)]
    pub packages: &'static [&'static str],
    /// The megabytes of these to download.
    pub download: u32,
    /// What its apps find in their environment.
    #[serde(skip)]
    pub environment: &'static str,
    /// Shows it in one window, until the user logs out. Ours needs none.
    #[serde(skip)]
    pub command: Option<&'static str>,
}

pub const DESKTOPS: &[Desktop] = &[
    Desktop {
        id: "localdesktop",
        name: "Local Desktop",
        packages: &[
            "kate",
            "okular",
            "gwenview",
            "ark",
            "kcalc",
            "breeze",
            // For the screen in calls: see `portal::install`.
            "wireplumber",
            "xdg-desktop-portal-wlr",
        ],
        download: 244,
        environment: "WAYLAND_DISPLAY=wayland-0 DISPLAY=:0 XDG_SESSION_TYPE=wayland \
            XDG_CURRENT_DESKTOP=LocalDesktop QT_QPA_PLATFORMTHEME=kde KDE_SESSION_VERSION=6 \
            QT_PLUGIN_PATH=/usr/lib/qt6/plugins/kiconthemes6 \
            XDG_CONFIG_DIRS=/etc/xdg/localdesktop:/etc/xdg",
        command: None,
    },
    Desktop {
        id: "plasma",
        name: "KDE Plasma",
        packages: &[
            "plasma-desktop",
            "plasma-pa",
            "kscreen",
            "konsole",
            "dolphin",
            "kate",
        ],
        download: 393,
        environment: "XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=KDE",
        command: Some(PLASMA),
    },
    Desktop {
        id: "gnome",
        name: "GNOME",
        packages: &[
            "gnome-shell",
            "mutter-devkit",
            "wireplumber",
            "gnome-control-center",
            "gnome-console",
            "gnome-text-editor",
            "gnome-backgrounds",
            "nautilus",
        ],
        download: 317,
        environment: "XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=GNOME",
        command: Some(GNOME),
    },
    Desktop {
        id: "mate",
        name: "MATE",
        packages: &[
            "mate-session-manager",
            "mate-panel",
            "marco",
            "mate-settings-daemon",
            "mate-control-center",
            "mate-notification-daemon",
            "mate-media",
            "mate-themes",
            "mate-icon-theme",
            "mate-backgrounds",
            "mate-terminal",
            "caja",
            "pluma",
        ],
        download: 132,
        environment: "DISPLAY=:0 XDG_SESSION_TYPE=x11 XDG_CURRENT_DESKTOP=MATE",
        command: Some(MATE),
    },
    Desktop {
        id: "lxqt",
        name: "LXQt",
        packages: &[
            "lxqt-session",
            "lxqt-panel",
            "lxqt-config",
            "lxqt-themes",
            "lxqt-notificationd",
            "lxqt-qtplugin",
            "lxqt-runner",
            "openbox",
            "xorg-xrdb",
            "pcmanfm-qt",
            "qterminal",
            "featherpad",
        ],
        download: 89,
        environment: "DISPLAY=:0 XDG_SESSION_TYPE=x11 XDG_CURRENT_DESKTOP=LXQt",
        command: Some(LXQT),
    },
    Desktop {
        id: "xfce",
        name: "Xfce",
        packages: &[
            "xfce4-session",
            "xfce4-panel",
            "xfwm4",
            "xfdesktop",
            "xfce4-settings",
            "xfce4-terminal",
            "xfce4-notifyd",
            "xfce4-pulseaudio-plugin",
            "thunar",
            "mousepad",
        ],
        download: 19,
        environment: "DISPLAY=:0 XDG_SESSION_TYPE=x11 XDG_CURRENT_DESKTOP=XFCE",
        command: Some(XFCE),
    },
];

/// What the commands below build on, with `$ID` and `$DPI`. What they set here are only defaults:
/// the user's own settings win. Each desktop has its own for GTK, or they would change each
/// other's fonts and sizes.
pub const TOOLS: &str = r#"
xdg=$XDG_RUNTIME_DIR/xdg
export XDG_CONFIG_DIRS=$xdg:/etc/xdg DCONF_PROFILE=$xdg/profile
export XDG_DATA_DIRS=$xdg:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}
# There is no system bus. They can do without its services, but not without an answer.
export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
mkdir -p $xdg ~/.config
echo "user-db:$ID" > $DCONF_PROFILE
css=~/.config/gtk-4.0/gtk.css
head -1 $css 2>/dev/null | grep -q "Written by Local Desktop" && rm $css

# Some only have whole scales.
scale=$(((DPI + 48) / 96))

write() {
    mkdir -p "$(dirname "$xdg/$1")"
    cat > "$xdg/$1"
}

# Android ends apps with more than 32 processes, so what has nothing to do here doesn't start: the
# search index, and what looks after hardware, which Android does.
for name in geoclue-demo-agent localsearch-3 polkit-kde-authentication-agent-1 powerdevil; do
    printf "[Desktop Entry]\nType=Application\nName=$name\nExec=true\nHidden=true\n" |
        write autostart/$name.desktop
done
printf "[D-BUS Service]\nName=org.gtk.vfs.UDisks2VolumeMonitor\nExec=/bin/false\n" |
    write dbus-1/services/org.gtk.vfs.UDisks2VolumeMonitor.service

gsettings_defaults() {
    write dconf/defaults
    dconf compile $xdg/defaults $xdg/dconf
    echo "file-db:$xdg/defaults" >> $DCONF_PROFILE
}

# An X server with the whole screen. PRoot's shared memory would crash it.
x11() {
    WAYLAND_DISPLAY=localdesktop Xwayland :0 -noreset -hidpi -extension MIT-SHM &
    until [ -S /tmp/.X11-unix/X0 ]; do kill -0 $! || exit; sleep 0.1; done
}

"#;

/// It locks the screen, and searches all files for its index, unless told otherwise. Its loading
/// screen keeps the CPU from loading, and only the user's own settings turn it off. Our desktop puts
/// its colors away.
const PLASMA: &str = r#"
write kscreenlockerrc <<END
[Daemon]
Autolock=false
END
write baloofilerc <<END
[Basic Settings]
Indexing-Enabled=false
END
# The panel would start with a button for an app store that knows no pacman.
panel=plasma/layout-templates/org.kde.plasma.desktop.defaultPanel
write $panel/metadata.json < /usr/share/$panel/metadata.json
sed 's/^panel.addWidget("org.kde.plasma.icontasks")/const tasks = &\
tasks.currentConfigGroup = ["General"]\
tasks.writeConfig("launchers", ["preferred:\/\/filemanager", "applications:org.kde.konsole.desktop",\
    "preferred:\/\/browser", "applications:systemsettings.desktop"])/' /usr/share/$panel/contents/layout.js |
    write $panel/contents/layout.js
# Where there is systemd, that starts it again after a crash.
sed "s/^Exec=.*/Exec=sh -c 'until plasmashell --no-respawn; do sleep 1; done'/" \
    /etc/xdg/autostart/org.kde.plasmashell.desktop | write autostart/org.kde.plasmashell.desktop
[ -e ~/.config/ksplashrc ] || printf "[KSplash]\nEngine=none\n" > ~/.config/ksplashrc
[ -e ~/.config/kdeglobals.plasma ] && mv ~/.config/kdeglobals.plasma ~/.config/kdeglobals
# It would look for GPUs in /sys, which Android hides.
export KWIN_RENDER_NODES=/dev/dri/renderD128
WAYLAND_DISPLAY=localdesktop startplasma-wayland"#;

/// It has no way to run in a window but the one for its developers, which shares its screen with a
/// viewer. In a mode of its own it doesn't offer to stop that.
const GNOME: &str = r#"
write gnome-shell/modes/localdesktop.json <<END
{"parentMode": "user", "panel": {"left": ["activities"], "center": ["dateMenu"],
"right": ["screenRecording", "dwellClick", "a11y", "keyboard", "quickSettings"]}}
END
# Only its session manager could log out. The hot corner would hold back the first tap.
gsettings_defaults <<END
[org/gnome/desktop/lockdown]
disable-log-out=true
[org/gnome/desktop/interface]
enable-hot-corners=false
[org/gnome/shell]
favorite-apps=['org.gnome.Nautilus.desktop','org.gnome.Console.desktop','firefox.desktop','org.gnome.Settings.desktop']
END
# It tells once that there is no lock screen.
mkdir -p ~/.local/share/gnome-shell
touch ~/.local/share/gnome-shell/lock-warning-shown
# It wants to make this one itself.
rm -rf /tmp/.X11-unix
pipewire &
wireplumber &
WAYLAND_DISPLAY=localdesktop gnome-shell --mode localdesktop --devkit --wayland-display wayland-0"#;

/// The path of its default wallpaper is wrong, and it sets a wrong resolution when the screen turns.
const MATE: &str = r#"
gsettings_defaults <<END
[org/mate/desktop/interface]
window-scaling-factor=$scale
[org/mate/desktop/font-rendering]
dpi=$((DPI / scale)).0
[org/mate/settings-daemon/plugins/xrandr]
active=false
[org/mate/desktop/background]
picture-filename='/usr/share/backgrounds/mate/desktop/Stripes.png'
END
x11
mate-session"#;

/// Its icons for the desktop are files, which the other desktops would show too.
const LXQT: &str = r#"
sed "s/^DesktopShortcuts=.*/DesktopShortcuts=/" /usr/share/pcmanfm-qt/lxqt/settings.conf |
    write pcmanfm-qt/lxqt/settings.conf
write lxqt/session.conf <<END
[General]
window_manager=openbox
END
write lxqt/lxqt.conf <<END
[General]
icon_theme=Adwaita
END
write lxqt/panel.conf <<END
[quicklaunch]
apps\1\desktop=/usr/share/applications/pcmanfm-qt.desktop
apps\2\desktop=/usr/share/applications/qterminal.desktop
apps\3\desktop=/usr/share/applications/firefox.desktop
apps\size=3
END
x11
echo "Xft.dpi: $DPI" | xrdb -merge -nocpp
XDG_CONFIG_DIRS=$XDG_CONFIG_DIRS:/usr/share startlxqt"#;

const XFCE: &str = r#"
write xfce4/xfconf/xfce-perchannel-xml/xsettings.xml <<END
<?xml version="1.0" encoding="UTF-8"?>
<channel name="xsettings" version="1.0">
  <property name="Gdk" type="empty">
    <property name="WindowScalingFactor" type="int" value="$scale"/>
  </property>
  <property name="Xft" type="empty">
    <property name="DPI" type="int" value="$((DPI / scale))"/>
  </property>
</channel>
END
x11
xfce4-session"#;

const CHOICE: &str = "etc/localdesktop/desktop";

/// Nothing if the user was never asked.
pub fn choice() -> Option<&'static Desktop> {
    let id = fs::read_to_string(Path::new(arch_fs_root()).join(CHOICE)).ok()?;
    DESKTOPS.iter().find(|it| it.id == id.trim())
}

pub fn chosen() -> &'static Desktop {
    choice().unwrap_or(&DESKTOPS[0])
}

/// Takes effect at the next start.
pub fn choose(id: &str) -> io::Result<()> {
    let path = Path::new(arch_fs_root()).join(CHOICE);
    fs::create_dir_all(path.with_file_name(""))?;
    fs::write(path, id)
}
