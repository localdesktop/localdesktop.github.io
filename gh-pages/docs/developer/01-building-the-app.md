---
title: Building the app
description: Build the Local Desktop APK from source on macOS, Linux or Windows, in Docker, or on the phone itself.
---

```bash
git clone https://github.com/localdesktop/localdesktop.github.io.git
cd localdesktop.github.io
cargo apk run
```

This builds a debug APK, installs it on the connected phone and starts it. Run it in the root of the repository, where `cargo apk` is an alias for our own builder in `apk/`.

## What you need

- **[Rust](https://www.rust-lang.org/tools/install)** with Android's target: `rustup target add aarch64-linux-android`
- **The Android NDK**, for example with `brew install android-ndk` or from Android Studio. `cargo apk` looks at `ANDROID_NDK_HOME`, `ANDROID_NDK_ROOT`, `ANDROID_NDK` and `NDK_HOME`, then takes the newest one in the SDK's `ndk` folder, then Homebrew's.
- **`adb`**, to install the app.
- **An arm64 phone or emulator** with Android 7 or newer.

A JDK, Gradle and the Android SDK are only for [changes to the Java code](#java).

## Build

| Command | What you get |
|---|---|
| `cargo apk` | `target/apk/debug/localdesktop.apk` |
| `cargo apk --release` | `target/apk/release/localdesktop.apk` |
| `cargo apk --release --aab` | `target/apk/release/localdesktop.aab`, for Google Play |
| `cargo apk run` | A debug APK, installed and started |
| `cargo apk dex` | The Java code, compiled again |

| Option | What it does |
|---|---|
| `--debuggable`, `--no-debuggable` | Allows `run-as` and debuggers. On, except with `--release` |
| `--package <name>` | Builds a second app, **Local Desktop Dev**, next to the installed one |
| `--keystore <file>` | [Signs](#signing) with your key |
| `-o <file>` | Writes the package somewhere else |

`target` is cargo's target directory, so `CARGO_TARGET_DIR` moves the packages too. The library with all symbols, for a debugger, is `target/aarch64-linux-android/debug/liblocaldesktop.so`.

PRoot is always built in release, also for a debug APK.

## Signing

Without `--keystore`, the key is `~/.android/debug.keystore`, the one of Android Studio. If you have none, it is a debug key that is in the repository.

Your own key can be a PKCS#12 or JKS file. Its passwords come from `ANDROID_KEYSTORE_PASSWORD` and `ANDROID_KEY_PASSWORD`, its alias from `ANDROID_KEY_ALIAS`.

:::danger[Never uninstall the app to get past a signature error]
Android only updates an app with the same key, so a debug build doesn't install over a release. Uninstalling deletes Arch Linux with all its files. `cargo apk run` stops instead.
:::

To test a change on a phone with the release, take the [APK that GitHub signs](/docs/developer/contributing#what-happens-after-you-label-it). The label of the pull request also makes the releases.

## Java

The classes in `src/android/java/` are in the repository as `src/android/dex/classes.dex` too, so most builds need no JDK. After a change, `cargo apk` compiles them with `javac`, and with the build-tools and a platform from the Android SDK. If one is missing, it stops and says which.

Commit `classes.dex` and `sources.sha256` with your change.

## Docker

```bash
make build-docker
```

Rust and the NDK stay in the image. The release APK is `localdesktop.apk` in the root of the repository.

## On the phone

In [Termux](https://termux.dev/), Rust is all you need:

```bash
pkg i rust
cargo apk --release
termux-open target/apk/release/localdesktop.apk
```

Inside Local Desktop or `proot-distro`, `cargo apk` needs an NDK for ARM64 Linux. [Install the result as a second app](/docs/developer/inside/serving-agents#working-inside-local-desktop), or it ends the one you work in. [Anyone can code](/blog/2026/02/28/anyone-can-code) has the whole story.

## Other platforms

Only `arm64-v8a` works. Nobody has finished a port to another processor. These parts are made for arm64:

| Part | Where |
|---|---|
| The compiler's target | `TRIPLE` in `apk/src/native.rs` |
| The folder of the libraries | `lib/arm64-v8a/` in `apk/src/main.rs`, and `native` in `apk/src/res/pb.rs` for bundles |
| PRoot, with its registers and system calls | `proot/src/arch.rs` |
| The loader, with its assembly | `proot/src/bin/proot-rs-loader.rs` |
| The download of Arch Linux | `ARCH_FS_ARCHIVE` in `src/core/config.rs` |
