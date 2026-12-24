---
title: Patching dependencies
description: The one upstream project that Local Desktop still patches, Mesa for the GPU, with how to build and update it, and what to consider before adding another patch.
---

All libraries in `Cargo.toml` come unchanged from crates.io, and nearly everything in Linux comes unchanged from Arch Linux ARM. One thing doesn't: **Mesa**, the project with Linux' GPU drivers. This page is about that build, in `patches/build-mesa/`. What the drivers do for apps is in [Drawing the desktop](/docs/developer/inside/drawing-the-desktop#apps-that-use-the-gpu).

## Why our own Mesa

- **A driver that Arch leaves out.** Android lets apps open `/dev/kgsl-3d0`, the GPU device of phones with a Qualcomm chip. Mesa's driver Turnip can use it, but only if it was built for that (`-Dfreedreno-kmds=kgsl`), and the one in Arch Linux ARM isn't.
- **One patch.** On Wayland, Mesa only draws OpenGL with the GPU if the compositor names a Linux GPU device for it, a *render node*. Android has none that ours could name. With `0001-egl-wayland-zink-kopper-without-render-node.patch`, setting `LIBGL_KOPPER_DRI2` makes Mesa go on without one. The text at the top of the file explains the details.

It is installed in `/opt/localdesktop-mesa`, next to Arch's own Mesa and with another version name, so the two don't get in each other's way and `pacman` never touches it. `env.sh` switches to it, but only if `vkprobe`, a tiny program of ours, finds a GPU that Turnip supports. On all other phones Arch's Mesa stays in charge and draws with the CPU.

## Building it

You need Docker that can run `linux/arm64`: natively on a Mac with Apple silicon, through QEMU elsewhere, which is slow.

```sh
patches/build-mesa/build.sh
```

This writes `assets/guest-mesa.tar.xz`, which is committed, so nobody else has to do this to build the app. Commit the new one together with your change.

To move to a new version of Mesa, change `MESA_VERSION` in the `Dockerfile` and build again. If the patch no longer fits, the build stops there.

## Testing it

You need a phone with a Qualcomm chip. Everywhere else, emulators included, the drivers aren't even unpacked, and a broken build looks fine. In the terminal of the desktop:

```sh
sudo pacman -S --needed mesa-utils
eglinfo -B -p wayland | grep renderer
```

The answer should have `zink` and `Turnip` in it. If it says `llvmpipe`, the CPU draws. If your new build doesn't seem to arrive on the phone at all, [the old one was kept](/docs/developer/inside/setting-up-linux#the-graphics-drivers).

To see whether a problem comes from our Mesa, start the app with the one from Arch. (To do that for the whole desktop, see [Setting up Linux](/docs/developer/inside/setting-up-linux#the-graphics-drivers).)

```sh
env -u VK_ADD_DRIVER_FILES -u MESA_LOADER_DRIVER_OVERRIDE \
  -u __EGL_VENDOR_LIBRARY_FILENAMES -u __GLX_VENDOR_LIBRARY_NAME firefox
```

## Before you add a patch

A patch is work forever: somebody has to understand it, and make it fit again, for every new version. So ask in this order:

1. Can we do without it, or do the little we need ourselves?
2. Will the project take the change? Then send it there, and wait for the release.
3. If it has to be a patch, do it like the one for Mesa: a single file in `patches/`, applied to the original source during the build, with the reason at its top. Then whoever updates it knows when it can go.

The old patches are in the history: `git log -- patches`.
