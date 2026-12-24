---
title: Reading the code
description: How to find your way in the Local Desktop repository, with a map of the folders, an order to read them in, the conventions, and where to start with a hang or a crash.
---

This page is for your first hour with the code. It helps you to get from something you see on the screen to the line that does it. What the parts do and why is in [Understanding the architecture](/docs/developer/understanding-the-architecture).

## The repository

| Folder | What is in it |
|---|---|
| `src/android/` | The app |
| `src/core/` | What doesn't need Android: a few constants, and the server of the wireless display |
| `proot/` | PRoot, a workspace of its own: `tracer/` watches the Linux programs, `loader/` starts them |
| `apk/` | `cargo apk`, which builds the package |
| `assets/` | What the app brings along: the setup page, fonts, icons, the GPU drivers for Linux |
| `patches/` | How [those GPU drivers](/docs/developer/patching-dependencies) are built |
| `src/bin/` | `build_docs`, which makes the [PDF manuals](/docs/developer/building-the-offline-manuals) |
| `gh-pages/` | This website |
| `vscode-extension/` | The [editor extension](/docs/developer/using-the-maintainer-tools) and the command-line tools for the phone |

To the compiler, `src/android/` only exists when it builds for Android: it is behind `#[cfg(target_os = "android")]` in `src/lib.rs`. The settings for VS Code and Helix in the repository tell rust-analyzer to look at the project that way. In another editor, set its cargo target to `aarch64-linux-android`, or it will show nothing useful in most files.

`src/core/` also compiles on your computer, and is the only Rust code with unit tests: `cargo test --lib`. To try the rest, you need a phone or an arm64 emulator.

## The app

| In `src/android/` | What is in it |
|---|---|
| `main.rs`, `app/` | The start, the main loop, and what happens on each event |
| `desktop/` | The desktop. The files directly in it serve both the Linux apps and our own shell, such as windows, input and drawing |
| `desktop/server/` | What Linux apps see of us: one file per topic of Wayland |
| `desktop/shell/` | What the user sees around the windows: bar, dock, launcher, title bars |
| `desktop/apps/` | Files, Terminal and Settings |
| `desktop/dbus/` | What Linux apps ask for over D-Bus: notifications, menus |
| `proot/` | Installing Linux, its user, and the command line of PRoot (PRoot itself is in the other `proot/`) |
| `java/` | The few things Android only offers to Java |
| `dex/` | That Java code, compiled. Never edit it by hand |
| `AndroidManifest.xml`, `res/` | What Android knows about the app before it runs |

The first line of most files, the one that starts with `//!`, says what the file is for. This prints a table of contents:

```sh
grep -rm1 '^//!' src/android proot/tracer/src
```

## Where to start reading

You don't need all of it. Pick what you want to change, but take the first two in any case. Paths are in `src/android/`, except for the last one.

1. **The skeleton.** `main.rs`, then `app/build.rs`, `app/run.rs`, and `EventLoop::run` in `app/event_loop.rs`. After that you know everything that can wake the app.
2. **One turn of the desktop.** `Desktop::idle` in `desktop/mod.rs`. It accepts apps, reads their messages, draws, and says how long to sleep. Nearly all other code in `desktop/` is called from here or from `Desktop::handle`, which gets the input.
3. **A click.** `on_mouse` in `event_loop.rs`, `Desktop::handle` and `Desktop::button` in `desktop/mod.rs`, then `send_button` in `desktop/server/seat.rs` for a Linux app. For something of ours it becomes an egui event instead.
4. **A window.** An app asks for one in `desktop/server/toplevel.rs`, it gets a place in `desktop/windows.rs`, a title bar in `desktop/shell/frame.rs`, and reaches the GPU in `desktop/render.rs`.
5. **An app of ours.** The `App` trait in `desktop/apps/mod.rs`, then `desktop/apps/settings.rs`, the simplest one.
6. **The installation.** `setup` and `run_steps` in `proot/setup.rs`.
7. **PRoot.** `tracer/src/supervisor.rs` in the `proot/` folder of the repository. Read [Running Linux programs](/docs/developer/inside/running-linux-programs) before, or it will look like magic.

## Habits of the code

- **Points and pixels.** Android counts in pixels, the desktop in points, which are scaled up to a readable size (`Screen::scale`). Types from egui, like `Pos2` and `Rect`, are nearly always in points. The exceptions are the input that comes from Android and the drawing in `render.rs`.
- **Two kinds of paths.** `/etc/passwd` in Linux is `files/arch/etc/passwd` in the app's folder. Code that opens files of Linux puts `arch_fs_root()` in front. Links are the trap: a link to `/usr/share/x` would lead out of Linux, to Android's own root folder. `host_path` in `desktop/pictures.rs` gets this right if the file itself is a link, and `Linux::real` in `desktop/apps/files/linux.rs` also if a folder on the way is one. If a file is "not found" although you see it in the terminal, look here first.
- **Change now, draw later.** Code that changes what is on the screen doesn't draw. It sets `stale_layout` or `stale_pictures` on the `Server`, and the next `idle` does the rest.
- **Ask now, act later.** While the shell draws, it goes through the list of windows, so it can't close one at the same time. It pushes an `Action` (`desktop/shell/mod.rs`) instead, and `Shell::act` carries them out after everything is drawn.
- **Locks survive a panic.** `lock().unwrap_or_else(PoisonError::into_inner)` takes a lock even if a thread panicked while it held it. One broken worker shouldn't end the desktop.
- **`log::error!` sends a report to the maintainers.** For things that can go wrong on a healthy phone, use `log::warn!`.
- **Shell scripts live in strings.** What runs in Linux at the start is in `desktop/session.rs`, `proot/setup.rs` and `proot/desktops.rs`. Test such a line in the terminal before you put it there.
- **Old names.** `PolarBearApp` and `PolarBearBackend` come from the first name of the project. And *guest* has two meanings: mostly it is all of Linux, but `Server::is_guest` means that another desktop, such as Xfce, runs in place of ours.

## Who calls this?

Rust code is easy to follow with your editor. It loses the trail where the call goes through something else:

| You are looking at | Search for |
|---|---|
| A Java method that nobody calls | Its name in quotes. Rust calls it with `call_java(app, "Speaker", "play", ...)` |
| A Rust function named `Java_io_github_localdesktop_...` | The end of its name, such as `nativeOnMessage`, in `java/` |
| A Java class that nobody uses | `AndroidManifest.xml`. Android starts activities, services and the clipboard provider |
| An event such as `AppUserEvent::Typed` | The same words. They lead to the `send_event` that sends it, and to `PolarBearApp::user_event`, which handles it |
| A Wayland request, such as `set_title` | `Request::SetTitle` in `desktop/server/`. The `Dispatch` trait calls that code when the message arrives |
| A text or a button on the screen | The text itself. It is in the code, in English |
| A system call, such as `openat` | Its name in capitals, in `proot/tracer/src/syscall/translate.rs` |

## When it crashes or hangs

**The whole app is gone.** Run `crash_report`. It finds panics of our Rust code, crashes in native code with the lines they happened in, and exceptions in Java. After a panic on `android_main` the app ends itself, so there may be a native crash for the same moment: the panic is the one to read. If it finds nothing, Android probably stopped the app, see [Random crashes](/docs/developer/bug-cheat-sheet/random-crashes).

```sh
node vscode-extension/bin/localdesktop.cjs crash_report
node vscode-extension/bin/localdesktop.cjs logcat --since launch
```

**The whole desktop stands still**, even the clock and the dock. Then `android_main` waits for something. In VS Code, attach the debugger with the launch configuration **Local Desktop: Attach to Running App**, pause the app, and look for the thread that has `android_main` in its stack. The innermost calls show what it waits for: mostly a lock, a file, or a program that it started. If it sits in `poll_events`, it isn't stuck but sleeps, and nobody told it that there is something to do.

**One Linux app stands still**, and the rest works. Start it from the terminal with [`WAYLAND_DEBUG=1`](/docs/developer/wayland/reading-protocols-and-logs#listening-in) and look at the last lines. If it waits for an answer from us, search for the request in `desktop/server/`. If it says nothing at all, it waits for something in Linux, and [PRoot can tell](/docs/developer/inside/running-linux-programs#looking-inside) which system call was the last.

**A Linux app doesn't start.** Start it from the terminal and read what it prints. What apps print when you start them from the dock is in the logs too: errors under the tag `RustStdoutStderr`, normal output only in debug builds.

**The setup fails.** Its log is on the setup page, in logcat with `Setup:` in front of each line, and in a file:

```sh
adb shell run-as io.github.localdesktop cat files/setup.log
```

`run-as` only works with debug builds.

**Something that Java should do doesn't happen.** Search the logs for `Java failed at`. A misspelled name of a class or method shows up there and nowhere else.

[Running and debugging](/docs/developer/running-and-debugging) explains the debugger, and [Reading the logs](/docs/developer/reading-the-logs) the logs. When you have changed something and want to send it, continue with [Contributing](/docs/developer/contributing).
