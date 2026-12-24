---
title: Packaging the app
description: How cargo apk builds a signed APK or AAB without Gradle, a JDK or the Android SDK, and how to add a permission, a resource, a Java class, an asset or a program.
---

`cargo apk` is a Rust program in `apk/`. It writes Android's file formats itself, so a build needs only Rust and the NDK. How to use it is in [Building the app](/docs/developer/building-the-app).

![What is in an APK and an AAB, and which file writes it](/img/inside/apk-and-aab.svg)

A phone can't install an AAB. Google Play builds APKs from it.

## Adding something

- **A permission:** in `src/android/AndroidManifest.xml`. A typo gives no error, only a permission you never get. Some, like the microphone, also need a question while the app runs.
- **An icon or a text:** in `src/android/res/`, used from XML as `@mipmap/name` or `@string/name`.
- **A Java class:** in `src/android/java/io/github/localdesktop/`. Java 8 and Android's own classes only. Commit both files in `src/android/dex/` with it. Activities, services and receivers also need an entry in the manifest.
- **An asset:** its path in `assets` in `Cargo.toml`. Rust reads it with `asset_manager()`, a WebView from `file:///android_asset/`. Linux programs can't see it.
- **A program that runs outside of Arch:** in `bins` in `Cargo.toml`. Rust only. Start it from `native_library_dir`.

The app's icon exists twice, in five sizes each: `ic_launcher.png` for Android 7, `ic_launcher_foreground.png` for newer versions.

## Traps

- **Don't commit `sources.sha256` without `classes.dex`.** The build works, and the app keeps the old Java code.
- **Don't write a resource number in code.** The numbers change with every new resource, and there is no `R` class.
- **Don't touch an APK after the build**, not even with `zipalign`. The signature covers the whole file.
- **Don't remove `extractNativeLibs`.** Android only runs programs from the folder of the native libraries, and only unpacks files called `lib*.so`. That is why PRoot is packaged as `libproot_rs.so`. For an AAB, `bundle_config` in `apk/src/res/pb.rs` says the same.
- **Don't set `RUSTFLAGS`.** Cargo then ignores the flag for 16 KB pages, and the app doesn't start on phones that have them. Use `CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS`.
- **Raise the version in `Cargo.toml` for Google Play.** It refuses a version code that it has seen. 4.0.1 becomes 17039361.

## An attribute is newer than our list

The build stops with `attribute android:...: not found`. `apk/src/res/framework.txt` has the attributes of Android 16. Make it again from a newer platform:

```sh
aapt2 dump resources "$ANDROID_HOME/platforms/android-37/android.jar" > /tmp/framework.txt
cargo apk gen-framework /tmp/framework.txt
```

## Checking an APK

A phone only says that it can't install the file. The tools of the SDK, in `$ANDROID_HOME/build-tools/`, say why:

```sh
APK=target/apk/debug/localdesktop.apk
aapt2 dump badging $APK                  # name, version, permissions
apksigner verify -v --print-certs $APK   # "Verifies", and true for v2 only
for lib in $(unzip -Z1 $APK 'lib/*'); do # every LOAD line ends with 0x4000 or more
  unzip -p $APK $lib | $ANDROID_NDK_HOME/toolchains/llvm/prebuilt/*/bin/llvm-readelf -lW - | grep LOAD
done
```

For an AAB, [bundletool](https://developer.android.com/tools/bundletool) makes an APK like Google Play does:

```sh
bundletool build-apks --mode=universal --bundle=target/apk/release/localdesktop.aab --output=localdesktop.apks
```

## What doesn't work

- Other processors than `arm64-v8a`.
- Nine-patch images, `declare-styleable`, resources from libraries, Java libraries.

## Where to look

| File | What |
|---|---|
| `Cargo.toml`, `[package.metadata.android]` | Assets and programs |
| `apk/src/main.rs` | Options, order of the steps, list of files in the package |
| `apk/src/config.rs` | Version code |
| `apk/src/native.rs`, `sdk.rs` | Finds NDK and SDK, runs cargo |
| `apk/src/dex.rs` | Java |
| `apk/src/res/` | Manifest and resources |
| `apk/src/pack/` | Zip and signatures |
