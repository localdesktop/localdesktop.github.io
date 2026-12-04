---
title: Setup and the guest system
---

## Setup stages

`setup()` in `src/android/proot/setup.rs` runs these in order on every start. A stage that has nothing to do returns at once; one with long work returns a thread, and the app shows the progress page.

| # | Stage | What it does |
|---|---|---|
| 1 | `setup_rootfs` | Download (resumable, 10 attempts), verify and extract the rootfs; replace the `resolv.conf` symlink |
| 2 | `simulate_linux_sysdata_stage` | Fake `/proc` entries, including an empty PCI list so Firefox keeps hardware rendering |
| 3 | `setup_machine_id` | Seed `/etc/machine-id` for D-Bus |
| 4 | `prepare_apt` | apt/dpkg settings, `policy-rc.d`, stand-in tools, Mozilla's apt repository |
| 5 | `install_dependencies` | Run the install command until the check command succeeds (10 attempts) |
| 6 | `setup_pipewire_package_lock` | `apt-mark hold` the PipeWire packages, to stay compatible with the Android-side PipeWire |
| 7 | `setup_firefox_config` | Firefox preferences for running without a sandbox |
| 8 | `setup_fake_bwrap` | Replace `bwrap`, since Android has no user namespaces |
| 9 | `setup_guest_mesa` | Unpack Turnip/Zink, only if `/dev/kgsl-3d0` opens |
| 10 | `setup_tweak_tool` | Unpack the Tweak Tool |
| 11 | `setup_deviceinfo` | Describe the device to Lomiri |
| 12 | `setup_lomiri_session` | Write the session scripts, shim, systemd stand-in and workarounds |
| 13 | `fix_xkb_symlink` | Make the xkb symlink relative |

Assets are unpacked from Rust, because the guest's own `tar` fails with `ENOSYS` under PRoot on some devices. They are unpacked again only when the app version or asset size changes.

After a first install the user has to restart the app.

## Configuration

`/etc/androlomiri/androlomiri.toml` inside the guest:

```toml
[user]
username = "root"

[command]
check = "..."    # succeeds when the desktop is installed
install = "..."
launch = "/usr/local/bin/androlomiri-session {session_args} 2>&1"

[session]
sound = true     # false adds --no-sound
gpu = true       # false adds --no-gpu
mode = "auto"    # auto | phone | tablet | desktop
grid_unit = 0    # pixels per grid unit; 0 derives it from the density
```

As upstream, a `try_` key applies once and is then commented out, and a malformed file falls back to the defaults.

## Packages and recommends

The package list is `DESKTOP_PACKAGES` in `src/core/config.rs`, and the check command is generated from it.

Recommended packages are installed (`APT::Install-Recommends "true"`). This was measured at roughly 100 extra packages, 340–370 MB of download and 1 GB on disk. apt only installs recommends of packages it is installing, so `guest-tools/androlomiri-install-recommends` installs the missing recommends of what was already there:

- It dry-runs first and skips anything that would **remove** an installed package. On Ubuntu, some recommends conflict with Lomiri and the two would undo each other forever.
- It writes `/var/lib/androlomiri/recommends-installed`, which the check command requires.

Firefox comes from Mozilla's repository, pinned above the distro's.

## Making packages install under PRoot

| Problem | Workaround |
|---|---|
| apt cannot switch to the `_apt` user | `APT::Sandbox::User "root"` |
| Maintainer scripts try to start services | `/usr/sbin/policy-rc.d` exits 101 |
| `systemd-sysusers` and `systemd-tmpfiles` (systemd 262) fail with "Protocol driver not attached" | Python stand-ins, `dpkg-divert`ed over the real tools |
| The `systemd` package's own post-install script fails | Made a no-op, only when the package is stuck half-configured (`BROKEN_POSTINST_PACKAGES`) |
| An interrupted install leaves locks behind | Locks removed and `dpkg --configure -a` run before each attempt |
| Docs and man pages cost unpack time | Excluded in `dpkg.cfg.d` (copyright files kept) |
| dpkg reports held packages as `hold ok installed` | The check matches ` ok installed` |

On a Moto G30 with eMMC storage, a clean Resolute install took about 64 minutes: about 52 for the main apt run and 10 for the recommends pass.
