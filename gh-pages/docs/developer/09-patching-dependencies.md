---
title: Patching dependencies
description: Which upstream projects Local Desktop patches, what each patch does, and what replaced the ones it no longer needs.
---

There is a `patches` folder at the root of the repository, for upstream projects that we had to change.

Local Desktop is built on top of niche, cutting-edge technologies, and we used to carry patched copies of several of them. Each one took a while to understand, to update and to build, so we now ask what we need from a library before we patch it. Often that is so little that our own code does it in fewer lines than the patch.

## build-mesa

A Docker build of [Mesa](https://mesa3d.org) for the Arch Linux ARM guest, producing `assets/guest-mesa.tar.xz` (run `patches/build-mesa/build.sh`, which needs Docker with `linux/arm64`). It enables the KGSL backend for Turnip, which Arch Linux ARM's Mesa leaves out, and carries one patch: Zink can present through kopper on Wayland compositors that offer no DRM render node, which is how labwc runs under proot. See [Understanding the architecture](/docs/developer/understanding-the-architecture#gpu-acceleration-in-the-guest).

## What we no longer patch

| Project | What replaced it |
|---|---|
| [termux/proot](https://github.com/termux/proot) | Our own PRoot in Rust, in the `proot/` workspace. It keeps the on-disk formats (`.proot-meta-file.*` files and `--link2symlink` hard links), so existing installs keep working |
| xbuild | `cargo apk`, in `apk/`. What we patched is now plain `src/android/AndroidManifest.xml` or part of `cargo apk` |
| winit | `src/android/app/event_loop.rs`, directly on `android-activity` |
| PipeWire and WirePlumber for Android | [A pipe](/docs/developer/bridging-sound-to-android) from PulseAudio in the guest |
| [Smithay](https://github.com/Smithay/smithay) | [Our own Wayland server](/docs/developer/understanding-the-architecture#the-frame-loop) for a single window, in `src/android/backend/wayland/` |
| libxkbcommon | Nothing. labwc has a keymap of its own, so we only send it key codes |

The old patches are in the git history, for example `git log -- patches/smithay`.
