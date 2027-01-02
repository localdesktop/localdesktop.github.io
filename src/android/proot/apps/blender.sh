# Blender from nixpkgs, as nobody else has it for Linux on arm64, with drivers that fit it.
# Runs after `TOOLS` of apps.rs, as root, where `install_nix` is the file next to this.

# Before the large download: Blender would only end with "Illegal instruction".
if ! grep -q ' atomics ' /proc/cpuinfo; then
    echo '==> ERROR: The processor of this phone is too old for Blender'
    exit 1
fi
if ! pacman -Qq localdesktop-nix > /dev/null 2>&1; then
    install_nix
fi
home=$(getent passwd "$user" | cut -d: -f6)
as_user() { runuser -u "$user" -- env HOME="$home" USER="$user" TMPDIR="$dir" "$@"; }

# What the build server of Nix made last. Asking nixpkgs itself would mean to unpack all of it.
hydra() { curl -fsSL -H 'Accept: application/json' "https://hydra.nixos.org/$1"; }
path() { grep -oE '"out":\{"path":"/nix/store/[a-z0-9]{32}-[A-Za-z0-9.+_-]+"' | cut -d '"' -f 6; }
echo '==> Downloading'
build=$(hydra job/nixpkgs/unstable/blender.aarch64-linux/latest-finished)
blender=$(path <<< "$build")
# From the same state of nixpkgs, or the drivers could need a newer glibc.
state=$(grep -oE '"jobsetevals":\[[0-9]+' <<< "$build" | grep -oE '[0-9]+$')
mesa=$(hydra "eval/$state/job/mesa.aarch64-linux" | path)

# Nix checks who signed them. The links keep them from being cleaned up.
as_user sh -euc '
    . "$HOME/.nix-profile/etc/profile.d/nix.sh"
    mkdir -p /nix/localdesktop
    nix-store --realise "$1" "$2" > /dev/null
    nix-store --realise "$1" --add-root /nix/localdesktop/blender
    nix-store --realise "$2" --add-root /nix/localdesktop/mesa
' sh "$blender" "$mesa" < /dev/null
echo '==> Preparing'

# Android can't follow links into /nix, so the desktop gets copies.
from=/nix/localdesktop/blender
install -d files/usr/bin files/run
install -Dm 644 $from/share/applications/blender.desktop files/usr/share/applications/blender.desktop
install -Dm 644 $from/share/icons/hicolor/scalable/apps/blender.svg \
    files/usr/share/icons/hicolor/scalable/apps/blender.svg
printf '#!/bin/sh\nexec %s/bin/blender "$@"\n' $from > files/usr/bin/blender
chmod 755 files/usr/bin/blender
# Where programs of Nix look for the driver of the GPU.
ln -s /nix/localdesktop/mesa files/run/opengl-driver

cat > files/.INSTALL <<END
post_remove() {
    rm -rf /nix/localdesktop
    runuser -u "$user" -- env HOME="$home" USER="$user" \
        "$home"/.nix-profile/bin/nix-collect-garbage > /dev/null 2>&1 || true
}
END
pack localdesktop-blender "${blender##*-blender-}" "3D graphics, from Nix" "" localdesktop-nix
