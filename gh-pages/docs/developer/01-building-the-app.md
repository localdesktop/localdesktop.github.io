---
title: Building the app
description: Build the Local Desktop APK from source on macOS, Linux, Windows, Docker or Termux, and how releases are made from pull request labels.
---

Local Desktop is one Rust crate, plus a few Java classes, packaged into an APK by `cargo apk`, our own builder in `apk/`. This page shows how to build it on a computer, in Docker, or on your phone.

## What you need

- [Rust](https://www.rust-lang.org/tools/install), with the Android target: `rustup target add aarch64-linux-android`
- The Android NDK. `cargo apk` finds it through `ANDROID_NDK_HOME` (or `ANDROID_NDK_ROOT`), then the newest one in `$ANDROID_HOME/ndk/`, then Homebrew's `android-ndk` (`brew install android-ndk`).
- `adb` (Android platform-tools) to install the app.

You don't need a JDK, Gradle or the Android SDK, unless you change the Java code (see [Changing the Java code](#changing-the-java-code)).

:::tip
If you use VS Code or Cursor, the [Local Desktop Dev extension](/docs/developer/using-the-maintainer-tools) has a **Doctor** that checks all of this for you and tells you what's missing.
:::

## Build

1. Clone the repository:

   ```bash
   git clone https://github.com/localdesktop/localdesktop.github.io.git
   cd localdesktop.github.io
   ```

2. Build a debug APK:

   ```bash
   cargo apk
   ```

   Or a release APK:

   ```bash
   cargo apk --release
   ```

   Run it from the repository root: `cargo apk` is an alias in `.cargo/config.toml` for the builder in `apk/`.

The APKs are in `target/apk/debug/localdesktop.apk` and `target/apk/release/localdesktop.apk` (in cargo's target directory, if you moved it with `CARGO_TARGET_DIR`).

| Command | What it does |
|---|---|
| `cargo apk` | Builds a debug APK |
| `cargo apk --release` | Builds a release APK |
| `cargo apk --aab` | Builds an Android App Bundle (`.aab`) for Google Play instead |
| `cargo apk run` | Builds, installs with `adb install -r` and starts the app |
| `cargo apk dex` | Recompiles the Java code, see [below](#changing-the-java-code) |

Building also takes `--features`, `--debuggable` or `--no-debuggable` (by default only non-release builds are debuggable, which `run-as` and LLDB need) and `-o <path>`. `cargo apk --help` lists every option.

`cargo apk` also builds our PRoot (the `proot/` workspace) in release, even for a debug APK, and packages it as `liblocaldesktop_proot.so` and `liblocaldesktop_proot_loader.so`. That's the `bins` entry of `[package.metadata.android]` in `Cargo.toml`, next to the assets and prebuilt libraries it packages. The Android manifest is `src/android/AndroidManifest.xml` and the resources are in `src/android/res/`.

For a debug build, the unstripped app library (with symbols, for a debugger or a crash report) is `target/aarch64-linux-android/debug/liblocaldesktop.so`.

Install it with `adb install -r <apk>`, or use `cargo apk run`. Only arm64 devices are supported.

### Signing

By default `cargo apk` signs with `~/.android/debug.keystore`, the key Android Studio and Gradle use, so an existing debug install upgrades in place. Without that file it uses a public debug key. To sign with your own key, pass `--keystore <file>` (PKCS#12 or JKS; passwords in `ANDROID_KEYSTORE_PASSWORD` and `ANDROID_KEY_PASSWORD`, alias in `ANDROID_KEY_ALIAS`) or `--pem <file>`.

:::danger
If `adb install` fails with a signature mismatch (for example, a debug build over a release from GitHub), **don't uninstall the app** unless you are ready to lose its data. Uninstalling deletes Arch Linux and everything in it. `cargo apk run` stops there for the same reason.
:::

### Changing the Java code

The Java classes in `src/android/java/` are compiled into `src/android/dex/classes.dex`, which is committed, so most builds don't need a JDK. When the Java code changes, `cargo apk` recompiles it if a JDK and the Android SDK's build-tools are installed, and tells you what's missing otherwise. `cargo apk dex` recompiles it on demand. Commit `classes.dex` and `sources.sha256` with your Java change.

### With `make` or Docker

The `Makefile` has two shortcuts:

- `make build` builds a release APK.
- `make build-docker` builds a release APK inside Docker (Rust and the NDK are set up in the `Dockerfile`), then copies it to `localdesktop.apk`. Use it if you don't want to install the toolchain.

## Release builds

You don't build releases yourself: GitHub Actions builds and signs them from the label on your pull request. See [Contributing](/docs/developer/contributing#the-release-label).

## FAQ

### Can I test a release-signed APK from a PR?

Yes, see [Contributing](/docs/developer/contributing#what-happens-after-you-label-it).

### Can I build on Termux?

Yes, right on your phone. See [Anyone Can Code](/blog/2026/02/28/anyone-can-code) for the whole story.

On Android, `cargo apk` uses Termux's own toolchain, so Rust is all you need:

```bash
pkg i rust
cargo apk --release
```

`bash scripts/build-termux.sh` does the same and prints where the APK is.

### Can I build inside Local Desktop, or Termux + `proot-distro`?

Not easily. Inside a Linux distro `cargo apk` cross-compiles with the NDK, and Google doesn't publish the NDK for ARM64 Linux. Use Termux on the same phone instead, it's the path we test.
