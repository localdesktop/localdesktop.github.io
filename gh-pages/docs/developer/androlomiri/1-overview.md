---
title: AndroLomiri overview
---

AndroLomiri is a fork of [Local Desktop](https://github.com/localdesktop/localdesktop.github.io). The Android app (Rust, NativeActivity, Smithay compositor, PRoot, PipeWire/AAudio) is upstream's. What the fork changes is the guest: a Debian or Ubuntu rootfs running the Lomiri shell instead of Arch Linux ARM running Xfce.

The other pages in the developer manual were written for Local Desktop. Where they disagree with this section about the guest (distro, desktop, paths, package manager), this section is right.

## What changed from upstream

| Area | Local Desktop | AndroLomiri |
|---|---|---|
| Guest | Arch Linux ARM, `pacman` | Ubuntu Resolute, Debian Trixie or Debian Testing, `apt` |
| Shell | Xfce on labwc | Lomiri on Mir, nested in the app's compositor |
| Guest root | fixed path | `<app files dir>/rootfs`, set at runtime (`config::guest_root()`) |
| Config file | `/etc/localdesktop/localdesktop.toml` | `/etc/androlomiri/androlomiri.toml`, with a new `[session]` section |
| Guest Mesa | `/opt/localdesktop-mesa` | `/opt/androlomiri-mesa` |
| Touch | gestures turned into pointer events | raw `wl_touch` |
| Output size | physical size reported in pixels | physical size in millimetres, from the display density |
| Startup | dark screen | logo until the guest draws its first frame |
| Process type | `ArchProcess` | `GuestProcess` |
| Crash reporting | Sentry | off (`SENTRY_DSN` is empty) |

The Rust crate, the library (`liblocaldesktop.so`) and the Java package of the keyboard accessibility service keep their upstream names, which keeps merging from upstream manageable.

## Merging from upstream

Take upstream's Android side; keep AndroLomiri's guest side. Upstream's `setup.rs` and `config.rs` are largely Xfce and Pacman specific.

| Upstream feature | Here |
|---|---|
| External display, phone as trackpad, mouse and keyboard fixes | Taken as is |
| Settings page in App info | Layered **on top of** the TOML file (upstream removed TOML). No "Android keyboard" switch |
| Android keyboard typing into the desktop | Off (`android_keyboard = false`): the guest relay is Squeekboard specific, and Lomiri uses Maliit |
| Clipboard sharing | Android side only. The guest bridge needs `wl-clipboard` to watch the selection through a data-control protocol. Not ported yet: Resolute's Mir has `ext_data_control_manager_v1`, none was found in Trixie's |
| Chromium and Electron `--no-sandbox` entries | `guest-tools/androlomiri-no-sandbox-entries`, a session hook |
| Secondary users and Private Space | Not needed: the guest root already comes from the app's files dir |
| PRoot fixes (`chmod` on bound folders, Node helper processes, `-H`) | Taken |

The clipboard provider's authority must be `<package>.clipboard`, or two flavors can't be installed side by side.

## Where things live

| Path | What |
|---|---|
| `flavors/*.toml` | One file per distro flavor |
| `manifest.template.yaml` | Android manifest, filled in per flavor |
| `src/core/config.rs` | Config file, package list, install and launch commands |
| `src/core/guest.rs` | Every script and file written into the guest. No Android types, so it is unit tested on the host |
| `src/android/proot/setup.rs` | Setup stages |
| `guest-tools/` | Python programs that run inside the guest |
| `patches/guest-shim/` | `LD_PRELOAD` shim for Lomiri |
| `patches/build-mesa/` | Turnip and Zink build |
| `tweak-tool/` | Lomiri Tweak Tool |
| `scripts/` | `build-flavor.sh`, `make-icons.py`, `check-turnip.sh` |

## Flavors

A flavor is a flat `key = "value"` file. `build.rs` reads the one named by `ANDROLOMIRI_FLAVOR` (default `trixie`) and exposes `id`, `label`, `package`, `distro`, `apt_suite`, `rootfs_url` and `rootfs_dir` to the crate as `FLAVOR_*` compile-time variables.

| File | Label | Package | Base |
|---|---|---|---|
| `resolute.toml` | AndroLomiri | `net.sollium.androlomiri.resolute` | Ubuntu Resolute (main flavor) |
| `trixie.toml` | AndroLomiri Debian | `net.sollium.androlomiri.trixie` | Debian Trixie |
| `canary.toml` | AndroLomiri Canary | `net.sollium.androlomiri.canary` | Debian Testing |
| `forky.toml` | AndroLomiri Debian | `net.sollium.androlomiri.forky` | Debian Forky. Not released until Forky is |

`distro` matters beyond the label: names starting with `Debian` get Debian's artwork and default-settings packages, and names starting with `Ubuntu` get `universe` enabled and the snap Firefox blocked.

Rootfs archives are served from `https://androlomiri.sollium.net/rootfs/`. `rootfs_dir` is the single top-level directory inside the archive. If `<archive>.sha256` is published next to it, the download is verified; otherwise verification is skipped with a warning.

## Building

```bash
cargo install --path patches/xbuild/xbuild --force
ANDROID_HOME=$HOME/Android/Sdk scripts/build-flavor.sh <resolute|trixie|canary> [--release]
```

The script:

1. Splits the flavor's `icon_source` into adaptive-icon layers (`scripts/make-icons.py`, needs Pillow and NumPy).
2. Renders `manifest.template.yaml` into `manifest.yaml`, and restores the previous file on exit. Permanent manifest changes go in the **template**.
3. Packs the Tweak Tool into `assets/lomiri-tweak-tool.tar.xz`.
4. Runs `x build` and copies the APK to `dist/AndroLomiri-<flavor>.apk`.

Two assets are prebuilt and committed, and are **not** rebuilt by that script:

| Asset | Rebuild with | Needs |
|---|---|---|
| `assets/libandrolomiri-shim.so` | `patches/guest-shim/build.sh` | `aarch64-linux-gnu-gcc`, against the oldest guest's glibc (Trixie) |
| `assets/guest-mesa.tar.xz` | `patches/build-mesa/build.sh` | Docker with `linux/arm64` |

The patched xbuild gained two keys for adaptive icons: `icon_background` (a `#RRGGBB` colour) and `icon_monochrome` (the themed-icon layer). It also scales icons with Lanczos filtering and renders the adaptive layers at 108dp.

## Testing

```bash
cargo test --lib
cd tweak-tool && python3 -m unittest lomiri_tweak_tool.test_backend
```
