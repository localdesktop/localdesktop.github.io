<!--
  This is the SPINE of the generated architecture PDF (see src/bin/build_docs.rs).
  The prose is curated; the code is not. Each snippet directive (the HTML-comment
  lines beginning with "snippet", expanded by build_docs) is replaced at build
  time with the named function pulled fresh from source, so the walkthrough can
  never drift out of sync with the code it describes.

  The order is deliberate: the program is flattened along its call stack rather
  than scanned file-by-file. We start at the one entry point the OS calls,
  android_main, follow the fork into the two backends, then cross over to how the
  APK that contains all of this gets built.
-->

# `android_main` — the one entry point

Local Desktop is an Android [`NativeActivity`](https://developer.android.com/ndk/reference/group/native-activity): there is no Java `main`, no `onCreate` we write. The NDK glue calls a single exported symbol, `android_main`, on a dedicated thread, and everything in this document hangs off that call.

`android_main` does four things in order: wire up logging and crash reporting, capture the Android handles we need later, build the event loop, and hand control to it. The last two lines are the whole program in miniature — **Phase 1: Setup** decides *what* we are (installer or desktop), **Phase 2: Run** drives it forever.

<!--snippet file=src/android/main.rs fn=android_main-->

`PolarBearApp::build` is where the fork is decided. It calls `setup`, which returns a *backend* — and the backend it returns is the entire branch this run will take.

<!--snippet file=src/android/app/build.rs fn=build-->

The two backends are the two halves of this chapter. There is no third option: a run is either still *installing the Linux environment* (WebView) or *running the desktop* (Wayland).

<!--snippet file=src/android/app/build.rs enum=PolarBearBackend-->

`setup` is the dispatcher. It first rejects unsupported devices outright, then runs the install pipeline. The crucial design choice is that `setup` **never blocks**: if the desktop is already installed we return the `Wayland` backend immediately, and otherwise the work is spawned onto a background thread and we return the `WebView` backend so the main thread is free to render install progress.

<!--snippet file=src/android/proot/setup.rs fn=setup-->

Once a backend exists, Phase 2 takes over. The event loop calls `resumed` every time the activity becomes visible, and this is the runtime fork that mirrors the setup fork: the WebView backend shows an HTML progress page; the Wayland backend sizes the desktop to the screen and launches it.

<!--snippet file=src/android/app/run.rs fn=resumed-->

## The WebView path — first-run installer

This path runs once in a device's life: the first time the app opens, before the Linux environment exists. Almost all of the *work* lives here — downloading a root filesystem, unpacking it, running `pacman`, and writing dozens of config files — but none of it is the product. It exists only to get the device to the point where the Wayland path can take over.

The user sees a local HTML page (`setup-progress.html`) in an Android WebView. The `resumed` arm above points that WebView at the page and passes it a port; the page opens a WebSocket back to the app to receive live progress.

`setup` works out which steps are left: download the root filesystem, unpack it, install the packages, and start the desktop. `run_setup` walks them on a background thread, which is why the main thread stays free to draw the page. A step that fails shows its error with a **Try again** button and runs again from where it stopped.

<!--snippet file=src/android/proot/setup.rs fn=run_steps-->

Installing the desktop is the step worth reading. `pacman` over a phone's network is unreliable, so `install_packages` clears any stale lock and retries, and turns each line of pacman's output into progress on the page.

<!--snippet file=src/android/proot/setup.rs fn=install_packages-->

The last step, `apply_fixes`, also runs on every later start, so that existing installs get them too: it fakes the `/proc` and `/sys` files Android hides, replaces Bubblewrap with a shim (Android has no user namespaces), unpacks the GPU drivers, and writes the Firefox, Xfce and labwc configuration.

<!--snippet file=src/android/proot/setup.rs fn=apply_fixes-->

Behind the progress page is `WebviewBackend::build`. It binds an ephemeral localhost port, then spins up two threads: one forwards `SetupMessage`s from the install pipeline to the connected browser, the other accepts the browser's WebSocket connection. The port it picked is the one handed to the WebView URL up in `resumed`.

<!--snippet file=src/android/backend/webview.rs fn=build-->

When the last step is done, the app swaps the page for the `Wayland` backend (`AppUserEvent::SetupFinished`), and the device never visits this path again.

## The Wayland path — the product

This is what Local Desktop *is*: a Wayland compositor running inside the Android NDK, with an Xfce desktop running as its client inside proot, shown in the native activity. The `Wayland` arm of `resumed` is its entry point. On every resume it sizes the desktop to the screen, marks the runtime active and launches the desktop session.

The desktop is one client with one window, because Xfce's own compositor, labwc, already arranged everything in it. So ours only does what labwc needs: a window that fills the screen, shared memory to draw it in, a mouse and a keyboard. `Server` (`server.rs`, `window.rs`, `seat.rs`) speaks the protocol, and the backend around it holds the sockets, the frame clock, and the touch-gesture bookkeeping that turns finger gestures into pointer events.

<!--snippet file=src/android/backend/wayland/mod.rs struct=WaylandBackend-->

`idle` runs after every batch of events. It reads what the client sent, draws what changed, at most once per display refresh, and tells the client when it may draw again. With nothing changing on screen it isn't called at all.

<!--snippet file=src/android/backend/wayland/event_handler.rs fn=idle-->

Drawing is a copy: `show` locks the window's own buffer, copies the changed rows from the client's shared memory, and posts it. There is no GPU context to set up, lose and restore, and the same function draws to the phone, a monitor and the wireless display's video encoder.

<!--snippet file=src/android/backend/wayland/screen.rs fn=show-->

`resize_desktop` runs every time the screen changes: it asks the window to fill the new size, and writes the size and UI scale to a file that a script in the guest watches, to pass them on to labwc with `wlr-randr`.

<!--snippet file=src/android/backend/wayland/event_handler.rs fn=resize_desktop-->

With the compositor live, `launch` starts the desktop. It guards against double-launch with an atomic flag, clears stale X11 lock files, then runs `startxfce4 --wayland` as the configured user *inside proot* on a background thread. From here, Xfce is a normal Wayland client of our compositor.

<!--snippet file=src/android/proot/launch.rs fn=launch-->

The other half of the product is input. `app/event_loop.rs` reads Android's events and `window_event` is their entry. It goes to `handle`, which passes it on to the client; touches are first resolved into taps, scrolls and drags (`gestures.rs`). Physical-keyboard events injected by the accessibility service take a parallel route through `user_event`.

<!--snippet file=src/android/app/run.rs fn=window_event-->

That is the whole runtime loop: resume → size the desktop → launch it → translate input → copy frames. While the app is in the background the client gets no frame callbacks, so it stops drawing. Everything below this line is about producing the `.apk` that ships all of the above.

# `cargo apk`: building the APK

The APK is built by `cargo apk`, the project's own builder in `apk/` (an alias in `.cargo/config.toml` runs it from the repository root). It needs only cargo and the Android NDK, and in Termux on the phone not even the NDK, since there is nothing to cross-compile.

`build` is the whole pipeline. It loads the project, makes sure the committed `classes.dex` matches the Java sources, cross-compiles the app's `cdylib` and the PRoot binaries, compiles `AndroidManifest.xml` and `res/` into their binary forms (stamping in the version code and the `debuggable` flag), then lays out the package (manifest, dex, resources, assets, and every native library under `lib/arm64-v8a/`) and signs it. An App Bundle holds the same entries under `base/`, in protobuf form.

<!--snippet file=apk/src/main.rs fn=build-->

Everything it packages is described by the repository itself: `Project::load` reads `cargo metadata` (package name, version, the `cdylib` target, the target directory), the `[package.metadata.android]` table in `Cargo.toml`, and the package name and minimum SDK from `src/android/AndroidManifest.xml`.

<!--snippet file=apk/src/config.rs fn=load-->

Cross-compiling is plain cargo, with the NDK's clang as linker and C compiler and a 16 KB maximum page size so the libraries load on 16 KB page devices. `build_app` builds the library and reads its path from cargo's JSON messages; `build_bins` does the same for PRoot, always in release, and names each binary `lib<name>.so` so that Android extracts it next to the app's library.

<!--snippet file=apk/src/native.rs fn=build_app-->

The result is a signed APK whose `cdylib` exports the `android_main` we started this document with. The call stack closes on itself.
