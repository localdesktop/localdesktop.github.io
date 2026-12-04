---
title: GPU acceleration
---

Android only lets apps open Qualcomm's KGSL device (`/dev/kgsl-3d0`), and distro Mesa doesn't talk to it. AndroLomiri ships its own Mesa in `/opt/androlomiri-mesa`, leaving the distro's untouched:

- **Turnip** (Vulkan) with the KGSL backend
- **Zink** (OpenGL and GLES on Vulkan), selected through glvnd
- `softpipe` as a last resort

Everything else renders with the distro's llvmpipe.

## Building

`patches/build-mesa/build.sh` builds in a `linux/arm64` Debian Trixie container (the oldest supported base, so one build runs on every flavor) and writes `assets/guest-mesa.tar.xz`.

:::caution
The guest uses the `env.sh` and `vkprobe` **inside the tarball**. Editing the files in `patches/build-mesa` does nothing until the asset is rebuilt or repacked.
:::

## Turning it on

The session sources `env.sh`, which keeps the GPU settings only if both checks pass:

1. `vkprobe` finds a Turnip device.
2. `vkprobe --gl`, run with the Zink settings, gets a `GL_RENDERER` that names Zink.

The second check exists because Turnip can see a GPU that Zink then refuses, and Mesa silently falls back to softpipe, which is slower than llvmpipe. Failures are explained in the app's log, on lines starting with `vkprobe:` or `androlomiri:`.

Turnip holds GPUs it hasn't passed conformance on at Vulkan 1.0, which Zink cannot use. `TU_DEBUG=noconform` is what made the Adreno 610 work (Vulkan 1.3, GLES 3.2).

| Variable | Effect |
|---|---|
| `ANDROLOMIRI_GPU=0` | Off (what `gpu = false` does) |
| `ANDROLOMIRI_GPU=force` | Skip the Zink check |

There is no dma-buf, so presentation goes through shared memory (`MESA_VK_WSI_DEBUG=sw`, `LIBGL_KOPPER_DRI2=1`).

## Checking a device

Run `sh scripts/check-turnip.sh` in the Terminal app on the phone. It changes nothing, saves `~/turnip-report.txt` and ends with a `RESULT:` line.
