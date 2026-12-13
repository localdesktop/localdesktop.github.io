---
title: Patching dependencies
description: Which upstream projects Local Desktop patches (xbuild, Smithay, winit, libxkbcommon, Mesa), what each patch does, and why.
---

There is a `patches` folder at the root of the repository. If you check it out, it contains source code of other libraries/dependencies that Local Desktop uses.

Local Desktop is built on top of niche, cutting-edge technologies. We frequently face situations where we have to make updates to the code of our libraries/components. Here is our approach: we temporarily clone the component/library and make changes to them. That allows us to move forward without blocking and experiment with features until they are stable enough so that we can create a pull request upstream.

What have we patched so far?

## xbuild
- [Support `use_cleartext_traffic` in `AndroidManifest.xml`](https://github.com/localdesktop/localdesktop.github.io/commit/a24091b1bb90ac16e680dcdb142db89a5ab86d88#diff-b65b875cc3637c77b2ef2e894f105babcf46a2fda6c065ba1a306fecd143cefc). During the setup phase, Local Desktop shows the documentation website in a webview, and it reports setup progress via WebSocket. Without this option, the WebSocket won't work.
- [Support `extract_native_libs` in `AndroidManifest.xml`](https://github.com/localdesktop/localdesktop.github.io/commit/5f1400b2d4feff70ca47ebc9259113ecb71d6d57). Local Desktop invokes the proot binary, which is placed in the native libs folder. In traditional Android applications, these libraries are intended to be loaded, not to be directly executed, thus they can either be put inside the APK, or extracted to the FS. In Local Desktop, we need the extracted native libraries so that we can invoke them directly.
- [Patch `gradle` build process](https://github.com/localdesktop/localdesktop.github.io/blob/main/patches/xbuild/xbuild/src/gradle/mod.rs):
  + Pick up `assets` when building with gradle.
  + Support signing if a `release-key.jks` is provided.
  + Compile Java (and Kotlin) sources, Android resources (`res/`) and ProGuard rules, so the app can have a few [Java classes](/docs/developer/reading-the-code#androidjava).
  + Declare services, activities with intent filters, `meta-data` and a separate `process` in `manifest.yaml`. The settings page and the keyboard service need these.
  + Pin the Android Gradle Plugin and Kotlin plugin versions, so builds don't break when a new one comes out.
- `runtime_bins` in `manifest.yaml`: build executables from another Cargo workspace (in release) and package each one as `lib<name>.so`, with `-` turned into `_`. This is how PRoot from `proot/` gets into the APK.
- Support building on an Android host (Termux), with an `aapt2` override, and NDK r28 for 16 KB page alignment.

The full history is in `git log -- patches/xbuild`.

## smithay

- Load `libEGL.so` instead of `libEGL.so.1`.
- Create a dummy 1x1 pbuffer surface and use it as both the draw and read surface when calling `eglMakeCurrent` to avoid the `EGL_BAD_MATCH` error. More details [here](/docs/developer/bug-cheat-sheet/egl-context#egl_bad_match).
- When a driver rejects the EGL 1.5 context attributes with `EGL_BAD_ATTRIBUTE`, retry with the older `EGL_CONTEXT_CLIENT_VERSION`. This fixed a crash when Android relaunches the app on some devices ([#208](https://github.com/localdesktop/localdesktop.github.io/pull/208)).

The first version of the patched code can be found [here](https://github.com/localdesktop/localdesktop.github.io/commit/58ffc6fc37da2d799db0d68b8549abe57fa2e636).

## winit

[winit](https://github.com/rust-windowing/winit) gives us the Android window and its input events. Our patches:

- Report mouse and touchpad pointer events, not only touches, so a real mouse works.
- Run on Android versions before 13.
- Expose `physical_key()` and make the key code module public, so keys from the [accessibility service](/docs/user/using-a-physical-keyboard) and the trackpad's keyboard can be mapped like real key presses ([#343](https://github.com/localdesktop/localdesktop.github.io/pull/343)).

Both Smithay and winit are wired in with `[patch.crates-io]` in `Cargo.toml`.

## build-libxkbcommon

The patched code and configurations are intended to make cross-compilation work, since this repository was originally created to build binaries for the host architecture. **Local Desktop does not intend to merge these changes back upstream, as the original repository is not designed for cross-compilation**.

## PRoot

PRoot is no longer a patched dependency. Local Desktop has its own, written in Rust, in the `proot/` workspace. It replaces the C [termux/proot](https://github.com/termux/proot) and keeps its on-disk formats (`.proot-meta-file.*` files and `--link2symlink` hard links), so existing installs keep working.

## build-mesa

A Docker build of [Mesa](https://mesa3d.org) for the Arch Linux ARM guest, producing `assets/guest-mesa.tar.xz` (run `patches/build-mesa/build.sh`, which needs Docker with `linux/arm64`). It enables the KGSL backend for Turnip, which Arch Linux ARM's Mesa leaves out, and carries one patch: Zink can present through kopper on Wayland compositors that offer no DRM render node, which is how labwc runs under proot. See [Understanding the architecture](/docs/developer/understanding-the-architecture#gpu-acceleration-in-the-guest).
