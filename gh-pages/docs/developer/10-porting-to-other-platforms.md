---
title: Porting to other platforms
description: What it takes to build Local Desktop for an Android ABI other than arm64-v8a, such as x86_64, and which parts are made for arm64.
---

Local Desktop only ships binaries for **arm64-v8a**. That covers almost every Android phone and tablet sold today. If you want to run it somewhere else, for example an x86_64 Android emulator or a Chromebook, you have to build it from source, and replace the parts that are made for arm64.

:::warning
This is an advanced topic, and nobody has done it end to end recently. Prepare to fix cross-compilation issues, and please share what you learn by editing this page.
:::

## What is arm64-only

Local Desktop's own code is Rust and Java, so it builds for any target Rust supports. The problem is everything else in the APK, which is prebuilt for arm64:

| What | Where | How it's built |
|---|---|---|
| The guest's GPU drivers | `assets/guest-mesa.tar.xz` | `patches/build-mesa/` (Docker, `--platform linux/arm64`) |
| The dynamic loader for the guest | `assets/ld-linux-aarch64.so.1` | From Arch Linux ARM |

On top of that, the Arch Linux root filesystem that the app downloads (`src/core/config.rs`) is the aarch64 one, which needs to change for another architecture. The GPU drivers (Turnip) only make sense on Qualcomm Adreno GPUs anyway, so you can skip them on other platforms: Local Desktop falls back to software rendering.

## Port the code

PRoot (`proot/`) is Rust, and `cargo apk` builds it for the same target as the app. It only implements arm64 today (see `proot/tracer/src/arch.rs`), so it needs porting first. On Android, executables inside an APK have to be named `lib*.so`, or the system won't extract them, which is why PRoot is called `liblocaldesktop_proot.so`.

The compositor swaps red and blue with NEON instructions (`Buffer::read` in `src/android/backend/wayland/window.rs`), which only exist on ARM. Its loop for the leftover pixels does the same without them.

## Build Local Desktop

If you unzip a Local Desktop APK, you will find `lib/arm64-v8a/liblocaldesktop.so`. That's where all the Rust code goes: the crate is a `cdylib` that Android's `NativeActivity` loads, and `android_main` is its entry point.

Normally you would build the `.so` with `cargo`, compile an `AndroidManifest.xml`, and zip everything into an APK. `cargo apk` does all of that, from `src/android/AndroidManifest.xml` and `[package.metadata.android]` in `Cargo.toml`. It only builds arm64-v8a today: add your ABI next to `Abi::ARM64` in `apk/src/native.rs` and use it in `build` in `apk/src/main.rs`. Then build with:

```bash
cargo apk --release
```

The APK is in `target/apk/release/localdesktop.apk`.
