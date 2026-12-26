# Local Desktop

Local Desktop helps you run a desktop Linux environment on your Android device.

**Note**: It is expected that you already have a usable desktop experience, i.e., a large enough display (tablet or DEX), a physical keyboard, and optionally a mouse/trackpad. **Local Desktop aims to bridge the gap between the two platforms, not trying to "simulate" the desktop experience by introducing inconvenient interactions**.

## About this fork
Original Local Desktop only accelerates graphics on Qualcomm Adreno devices, so Arm Mali phones such as the Pixel 9 Pro fall back to slow software rendering on the CPU. This fork adds full hardware GPU acceleration for Arm Mali devices by enabling zero copy buffer sharing in the Android Wayland compositor, importing guest graphics memory directly into Android GLES textures, and pairing it with a patched Mesa 27 PanVK and Zink driver stack. It also configures Wayland Firefox hardware compositing, fixes VLC video playback, and includes a bundled installer on the desktop so the driver can be built directly on the phone without cloning the repository.

In side by side tests on the Pixel 9 Pro running release v4.1.1, on screen Wayland OpenGL performance improves more than eightfold from a score of 84 at 261 percent CPU usage to 686 at 76 percent CPU usage, with window blur jumping from 21 to 555 frames per second. Off screen OpenGL benchmarks improve fourfold to fivefold while cutting CPU load from up to five cores down to well under a single core, and 1080p scores rise from 131 to 675. Vulkan performance in vkmark increases more than twelvefold from 223 to 2738 while dropping CPU usage from 335 percent to 38 percent, and Firefox switches from software rendering to hardware WebRender.

To install Mesa and the patches after setting up the app, open Install Mali GPU from the app launcher or run the installer script from your Desktop folder, enter your password when prompted so it can install the build dependencies and compile the driver, and then restart Local Desktop for GPU acceleration to take effect.


## How it works

1. An Arch Linux ARM64 filesystem is set up inside the app's internal storage.
2. Proot mounts the filesystem and provides a chroot-like environment.
3. A minimal built-in Wayland compositor runs in Android NDK.
4. The desktop is part of the app. Linux apps run in Proot and show up in it as Wayland or X11 windows.

![Three windows on the desktop of Local Desktop](./gh-pages/static/img/blog/own-desktop.webp)
_RS Code with the source code of Local Desktop, Settings, and the Android folders in Files. No configuration is required; just install and go._

## Getting Started

### How to build an APK

One command builds the APK, from the repository root:

```bash
cargo apk            # debug APK
cargo apk --release  # release APK
cargo apk run        # build, install with adb and start the app
```

The APK is written to `target/apk/<debug|release>/localdesktop.apk`. Only arm64 devices are supported.

#### Termux

You can build the APK directly on your Android device. No NDK, SDK or JDK is needed:

```
pkg i rust
cargo apk --release
```

Install the APK with `termux-open target/apk/release/localdesktop.apk`, but in some cases you may need to `mv` it to `~/storage/downloads` and install it from there. Make sure you have run `termux-setup-storage` before moving it outside Termux.

#### Linux/Mac/Windows

Along with Rust, you need the Android target and the Android NDK:

```bash
rustup target add aarch64-linux-android
brew install android-ndk # or the NDK from Android Studio's SDK Manager, or set ANDROID_NDK_HOME
```

Then run `cargo apk`, or trigger the default build task by pressing `Ctrl+Shift+B`. `cargo apk --aab` builds an Android App Bundle for Google Play.

#### Docker

If you have issues setting up your local development environment as detailed above, you can make use of the included Dockerfile to build an APK on a single command. This will take a long time so it's not recommended if you can make use of any of the other methods

```bash
make build-docker
```

The APK is copied to `localdesktop.apk` in the project root.

### How to develop

#### Termux

We recommend the following setup, but feel free to use your own favorite tools for development:

```
pkg install helix helix-grammars rust-analyzer
```

A wonderful thing about developing directly on Android is that an agent like [Codex on Termux](https://github.com/DioNanos/codex-termux) can **test the code for you** by running unit tests, reading the output, understanding what went wrong, and trying again. In my experience, this is not possible when cross-developing on other operating systems, so you have to run the tests yourself.

![Developing on Android](./gh-pages/static/img/dev-from-android.webp)


#### Linux/Mac/Windows

Recommended setup:

- **IDE**: Visual Studio Code

- **Extensions**:

  - [Rust Analyzer](https://marketplace.visualstudio.com/items?itemName=rust-lang.rust-analyzer)
  - Local Desktop Dev, the project's own extension in [`vscode-extension/`](./vscode-extension)
  - [CodeLLDB](https://marketplace.visualstudio.com/items?itemName=vadimcn.vscode-lldb) 1.11.4 or newer

- **Instructions**:

  1. Open Visual Studio Code.
  2. Press <kbd>F5</kbd> (the `Local Desktop: Debug on Android` configuration). This will:
     - Build the Rust code into an APK.
     - Install the APK on the selected device (USB or Wi‑Fi), and launch the app with LLDB attached.
     - Mirror the app's stdout/stderr into the Debug Console.

![It is easy to debug](./gh-pages/static/img/debugable.webp)

> **Tip**: You can debug the app on either a physical device or a virtual device.

For more instructions on how to work on this project, please visit the [Developer Manual](https://localdesktop.github.io/docs/developer/understanding-the-architecture).

## License

Local Desktop is under the [GNU GPL, version 3](./LICENSE).
