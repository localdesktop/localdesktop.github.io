---
title: Packaging the app
description: How cargo apk turns Rust, a few Java classes, PRoot and the resources into a signed APK or AAB without Gradle, a JDK or the Android SDK, and how to add something to it.
---

`cargo apk` is our own builder, a small Rust program in `apk/`. It compiles the app, collects everything Android needs around it, and writes one signed file: an APK that a phone can install, or an AAB (Android App Bundle) for Google Play. [Building the app](/docs/developer/building-the-app) shows how to use it. This page shows what it does, and what to change when you add something to the app.

The usual way is Gradle with the Android SDK and a JDK. That is a lot to download for one Rust library and a few Java classes. Our builder needs Rust and the NDK (Android's C compiler and linker), and [in Termux](/docs/developer/building-the-app#can-i-build-on-termux), on the phone itself, not even the NDK. The price is that we write Android's file formats ourselves, and support only the part of them that we use.

## What is in the file

Both formats are zip archives with fixed names inside:

![An APK and an AAB hold the same six things under other names, and each is written by one part of apk/src.](/img/inside/apk-and-aab.svg)

| Part | What it is |
|---|---|
| Manifest | The package name, activities, services and permissions. Android reads it before it runs any of our code |
| Resources | The icon, strings and a few XML files, with a table to find them by number |
| `classes.dex` | Our Java classes, compiled for Android |
| `lib/arm64-v8a/` | The Rust code: the app, PRoot (which runs the Linux programs) and PRoot's loader |
| `assets/` | Plain files that the app opens itself, such as the setup page and the GPU drivers |
| Signature | Proves that an update comes from the same people as the installed app |

An APK is for the phone. A phone can't install an AAB: Google Play takes it apart and builds APKs from it. So an AAB has the manifest and the resource table as protobuf (Google's format for structured data), and two more small files for Google's tools: `native.pb` lists the processor types, and `BundleConfig.pb` says how to build the APKs.

## The manifest and the resources

Android doesn't read XML as text. The manifest has to be **binary XML**, where attributes are numbers: `android:name` is `0x01010003`. `apk/src/res/xml.rs` does that translation, and `apk/src/res/arsc.rs` writes the table `resources.arsc`.

These numbers are fixed in `android.jar`, a file of the Android SDK. So that you don't need the SDK to build, we keep a list of them in `apk/src/res/framework.txt`, made from Android 16 (API 36). If you use an attribute that is newer, the build stops with the file, the line and `attribute android:...: not found`. Then make a new list, on a computer that has the newer platform, with its number in place of 36:

```sh
aapt2 dump resources "$ANDROID_HOME/platforms/android-36/android.jar" > /tmp/framework-dump.txt
cargo apk gen-framework /tmp/framework-dump.txt
```

Our own resources get numbers too, in the order of their types and names. **They change when you add a resource**, and there is no generated `R` class like in a Gradle project, so never write such a number in code.

Three things in the packaged manifest are not in `AndroidManifest.xml`: the version name, the version code and whether the app can be debugged. The version is the one in `Cargo.toml`, and `version_code` in `apk/src/config.rs` turns it into a number, so 4.0.1 becomes 17039361. Google Play refuses a code that isn't higher than the last one.

## The zip and the signature

`apk/src/pack/zip.rs` writes the archive. Two details matter:

- `resources.arsc` is stored without compression, at an offset that divides by 4, because Android maps it into memory instead of unpacking it. Android 11 and newer refuse to install the app otherwise.
- Every file has the same fixed date, so the time of the build doesn't end up in the package.

An APK is signed with APK Signature Scheme v2 (`apk/src/pack/v2.rs`), which covers the whole archive, not each file in it. **Nothing may change an APK after that**, not even `zipalign`. We leave out the older v1, because Android 7, the oldest version we support, already knows v2. An AAB gets the signature of a Java archive instead (`apk/src/pack/jar.rs`), since that is what Google Play takes.

Android only installs an update that is signed with the same key as the installed app. Which key `cargo apk` takes, and why you should never uninstall the app to get around this, is in [Signing](/docs/developer/building-the-app#signing).

## The native libraries

`apk/src/native.rs` runs cargo for `aarch64-linux-android`, with the NDK's clang as the linker.

PRoot is a program, not a library, and still it is packaged as `lib/arm64-v8a/liblocaldesktop_proot.so`. **Android doesn't let an app run programs from its data folder**, unless it was made for Android 9 or older. It does run what came with the package, from the folder of the native libraries, and only files called `lib*.so` get there. Two things belong together:

- `bins` in `Cargo.toml` names PRoot and its loader. The builder compiles and renames them, always in release: PRoot handles system calls of every Linux program, and a debug build would slow all of them down.
- `android:extractNativeLibs="true"` in the manifest makes Android unpack them. Without it, Android leaves the libraries inside the APK, and there is no file to run. For an AAB, `BundleConfig.pb` has to say the same.

How the Linux programs run in spite of that rule is in [Running Linux programs](/docs/developer/inside/running-linux-programs).

### 16 KB pages

Memory is handed out in pages. They were always 4 KB on Android, but newer devices can have 16 KB, and there a library only loads if its parts are aligned to 16 KB. Google Play asks for this too. It is one flag for the linker, `-z max-page-size=16384`, which `native.rs` passes for everything. PRoot's loader is built for 64 KB (`proot/loader/build.rs`), which fits both.

The flag travels in `CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS`. If you need flags of your own, add them to that variable: cargo ignores it when the plain `RUSTFLAGS` is set.

## The Java code

Compiling Java needs a JDK, and turning the result into Android's format needs `d8` and `android.jar` from the SDK. Few people change our Java code, so the result is committed: `src/android/dex/classes.dex`, and next to it `sources.sha256`, a hash over all Java files.

On every build, `apk/src/dex.rs` compares the hash. If it is the same, no Java tool runs. If not, it compiles again, or tells you what is missing. **Commit both files together with your Java change.** Without them, the build fails for everyone who has no JDK. With only the hash, it is worse: the build works, and the app silently keeps the old Java code.

## Checking the result

If you changed something in `apk/`, let Android's own tools read the file, because they say what is wrong where the phone only refuses to install. They are in `build-tools/<version>/` of the SDK, and `llvm-readelf` is in the NDK, whose folder should be in `ANDROID_NDK_HOME`:

```sh
APK=target/apk/debug/localdesktop.apk
aapt2 dump badging $APK
aapt2 dump xmltree --file AndroidManifest.xml $APK
apksigner verify -v --print-certs $APK
for lib in $(unzip -Z1 $APK 'lib/*'); do
  echo $lib
  unzip -p $APK $lib | $ANDROID_NDK_HOME/toolchains/llvm/prebuilt/*/bin/llvm-readelf -lW - | grep LOAD
done
```

- `aapt2 dump badging` prints the name, version, permissions and icons as Android sees them, and `xmltree` the whole manifest with its numbers.
- `apksigner` must say `Verifies`, and `true` for the v2 scheme. The other schemes are `false`.
- The loop shows how our three libraries want to be placed in memory. The last number of each `LOAD` line is the alignment, and must be `0x4000` or more, for [16 KB pages](#16-kb-pages).

For an AAB there is Google's [bundletool](https://developer.android.com/tools/bundletool). It needs Java, and makes APKs from a bundle, like Google Play does:

```sh
bundletool validate --bundle=target/apk/release/localdesktop.aab
bundletool build-apks --mode=universal --bundle=target/apk/release/localdesktop.aab --output=localdesktop.apks
```

The `.apks` file is a zip with a `universal.apk` in it. bundletool signs that with the debug key in `~/.android/debug.keystore`. If you don't have one, pass a key with `--ks`, or the phone won't install it.

## Adding something

**A permission.** Add a `<uses-permission>` line to `src/android/AndroidManifest.xml`. The builder doesn't know which permissions exist, so a typo gives no error, only a permission you never get. For some, like the microphone, the app also has to ask the user while it runs.

**An icon or another resource.** Put it in `src/android/res/`, in the folder that Android expects, and refer to it from XML as `@mipmap/name` or `@drawable/name`. The app's icon exists twice: `ic_launcher.png` is for Android 7, and newer versions put `ic_launcher_foreground.png` on the background from `mipmap-anydpi-v26/ic_launcher.xml`. Both pictures come in five sizes. Change all of them.

**A Java class.** Add the file to `src/android/java/io/github/localdesktop/`, run `cargo apk`, and commit the two files in `src/android/dex/`. An activity, a service or a receiver also needs its entry in the manifest. Write Java 8, and use only Android's own classes: the builder knows no Java libraries. [Starting up](/docs/developer/inside/starting-up) shows how to call it from Rust.

**An asset.** Add its path to `assets` in `[package.metadata.android]` in `Cargo.toml`. Only the last part of the path is kept: `assets/ui` becomes `assets/ui/` in the package, with everything in it, except files and folders whose names start with a dot. Rust opens it with `android_app.asset_manager()`, by its name without `assets/` in front, and a WebView with `file:///android_asset/`. It is not a file on the phone, so a Linux program can't see it until you copy it out.

**A program that the app starts outside of Arch.** It has to be a Rust program. Add it to `bins`, like PRoot, and start it from `native_library_dir` in the `ApplicationContext`.

## Current limits

- Only `arm64-v8a`.
- No nine-patch images, no attributes of our own (`declare-styleable`), and no resources from other packages. The builder stops with an error that says so.
- One `classes.dex`, which is plenty for our few classes.

## Where to look

| File | What |
|---|---|
| `Cargo.toml`, `[package.metadata.android]` | The assets, and the programs packaged as libraries |
| `apk/src/main.rs` | The command line, the order of the steps, and the list of files in the package |
| `apk/src/config.rs` | Reads `Cargo.toml`, and makes the version code |
| `apk/src/native.rs`, `apk/src/sdk.rs` | Find the NDK and the SDK, and run cargo |
| `apk/src/dex.rs` | The Java code |
| `apk/src/res/` | Manifest and resources: `xml.rs` for the XML, `table.rs` for the numbers and the AAB, `arsc.rs` for the APK |
| `apk/src/pack/` | The zip, both signatures, and the keys (`keys.rs`) |
