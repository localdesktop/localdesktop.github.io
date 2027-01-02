# The official installer of Nix, for the desktop's user alone: without systemd there is no daemon.
# Runs after `TOOLS` of apps.rs, as root, also for an app that comes from Nix. Here, because pacman's record of it comes last: until then
# it isn't installed, and a new try goes on where this one ended.

home=$(getent passwd "$user" | cut -d: -f6)
as_user() { runuser -u "$user" -- env HOME="$home" USER="$user" TMPDIR="$dir" "$@"; }

install -d -o "$user" /nix
install -d files/etc/nix files/etc/profile.d
cat > files/etc/nix/nix.conf <<'END'
# Written by Local Desktop. Your changes stay.
# Android has no namespaces and no user that may make them, which the sandbox of builds is made of.
sandbox = false
# Android's own filter is active already, and another one makes file lookups slow.
filter-syscalls = false
experimental-features = nix-command flakes
END
cat > files/etc/profile.d/localdesktop-nix.sh <<'END'
# Written by Local Desktop
case ":$PATH:" in
    *:"$HOME/.nix-profile/bin":*) ;;
    *) [ ! -e "$HOME/.nix-profile/etc/profile.d/nix.sh" ] || . "$HOME/.nix-profile/etc/profile.d/nix.sh" ;;
esac
END
# The installer already needs it. One of ours without a package is from a try that was cut short.
if ! pacman -Qq localdesktop-nix > /dev/null 2>&1 &&
    { [ ! -e /etc/nix/nix.conf ] || grep -q 'Written by Local Desktop' /etc/nix/nix.conf; }; then
    install -D -m 644 files/etc/nix/nix.conf /etc/nix/nix.conf
fi

# As on https://nixos.org/download, but with our file above in place of changes to the user's files.
# It checks what it downloads, and its text is in the log. Without the channel, whose 100,000 files and
# folders take PRoot very long to unpack.
as_user sh -euc '
    installer_dir=$(mktemp -d)
    echo "==> Downloading"
    curl -fsSL https://nixos.org/nix/install -o "$installer_dir/install"
    cat "$installer_dir/install"
    sh "$installer_dir/install" --no-daemon --no-modify-profile --no-channel-add
    rm "$installer_dir/install"
    rmdir "$installer_dir"
' < /dev/null
echo '==> Preparing'

version=$(as_user sh -euc '. "$HOME/.nix-profile/etc/profile.d/nix.sh"; nix --version')
echo "$version"

cat > files/.INSTALL <<END
post_remove() {
    chmod -R u+w /nix
    rm -rf /nix "$home"/.nix-profile "$home"/.nix-defexpr "$home"/.nix-channels \
        "$home"/.local/state/nix "$home"/.cache/nix
}
END
pack localdesktop-nix "${version##* }" "Nix, and all that was installed with it" etc/nix/nix.conf
