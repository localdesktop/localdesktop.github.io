---
title: Understanding the architecture
description: The parts of Local Desktop, what runs in which process, where Android and Linux meet, the rules behind the code, and which file does what.
---

Local Desktop is one Android app. It runs Arch Linux ARM without root, and it is the desktop that shows the Linux apps.

## Taken apart

<!-- part: homeart -->

![The app, Arch Linux and what goes between them](/img/inside/architecture.svg)

- **Linux runs on Android's kernel**, without a virtual machine. Its programs are files in the app's data folder. [PRoot](/docs/developer/inside/running-linux-programs) starts them, and makes them see that folder as `/`.
- **The app is the compositor**, the panel, the terminal and the file manager, all on one thread. Linux apps connect to it with [Wayland](/docs/developer/wayland/from-a-key-press-to-a-pixel).
- **Another desktop**, such as KDE Plasma, is a single window that fills the screen.

## One start in two phases

1. **Setup** looks at what is there, and takes the desktop or the setup page. The installation runs on a thread of its own.
2. **Run** is the [main loop](/docs/developer/inside/starting-up#the-main-loop). When the installation is done, the desktop takes the place of the page without a restart.

## What runs in which process

| Process | What |
|---|---|
| `io.github.localdesktop` | The desktop, on the thread `android_main`. Workers for all that is slow |
| `io.github.localdesktop:settings` | The settings in Android's App info. They can restart a desktop that is stuck |
| `libproot_rs.so` | [PRoot](/docs/developer/inside/running-linux-programs#several-proots-at-once): one for the session, one for PulseAudio, more for a while |
| `firefox`, `bash` and so on | Linux programs, each watched by its PRoot |

`node vscode-extension/bin/localdesktop.cjs app_status` lists them. To Android they are all one app, with one user and one set of permissions. They end together.

## Where the halves meet

Paths are those in Linux. On the phone they are below `files/arch`, except for `/dev` and Android's files.

| Where | What goes through |
|---|---|
| `/run/user/<uid>/wayland-0` | Windows, input, the clipboard |
| `/run/user/<uid>/bus` | D-Bus: notifications, menus |
| Standard input of the login shell | Commands that start apps, from `run` in `desktop/session.rs` |
| `/dev/pts/<number>` | Our terminal |
| `/tmp/localdesktop-sound` | [Sound](/docs/developer/inside/bridging-sound-and-camera) |
| `/android`, `~/Android` | [Android's files](/docs/developer/inside/bridging-files-and-apps) |
| The files themselves | Setup and Files read and write them without PRoot |

## Rules that shaped it

- **Android only starts programs that came with the APK.** So PRoot is packaged as a library, and maps Linux programs into memory.
- **Android may end us at any time.** What matters is on disk before we go on. Setup continues where it stopped.
- **One thread draws, so it never waits** for a Linux program, the network or Android's main thread. That belongs on a worker, which sends an event.
- **It runs on a battery.** Nothing changes, nothing is drawn. No timer looks for changes: the change wakes the loop.
- **Linux belongs to the user.** Our files in it are [written again at every start](/docs/developer/inside/setting-up-linux#written-at-every-start), and what PRoot stores keeps its format.
- **Everybody can build it**, even on a phone. So the APK builder is ours, and the compiled Java code is in the repository.

## What is ours and what isn't

| | |
|---|---|
| Ours | PRoot, compositor, shell, Files, Terminal, Settings, D-Bus client, main loop, APK builder |
| Libraries | `wayland-server` for Wayland's messages, `egui` for text and buttons, `alacritty_terminal` for terminals, `kbvm` for keyboard layouts, `str0m` for WebRTC |
| Arch Linux | `dbus-daemon`, PulseAudio, Xwayland, xwayland-satellite, the portal for file dialogs, all apps |

`pacman -Syu` updates the last row on every phone at another time, so a program can behave differently from the one you tested.

## Habits of the code

- **Points and pixels:** Android counts in pixels, the desktop in points. `Pos2` and `Rect` are in points, except in input from Android and in `render.rs`.
- **Paths:** put `arch_fs_root()` in front of a path in Linux. A link to `/usr/share/x` would lead out of Linux, so follow links with `host_path` in `desktop/pictures.rs`, or with `Linux::real` in `desktop/apps/files/linux.rs` if a folder on the way can be one.
- **Owners:** Rust code that writes into `files/arch` has to [record them](/docs/developer/inside/running-linux-programs#root-without-root), because PRoot doesn't see it.
- **Change now, draw later:** set `stale_layout` or `stale_pictures` on the `Server`, and the next `Desktop::idle` draws.
- **Ask now, act later:** while the shell draws, it can't change the list of windows. It pushes an `Action`, and `Shell::act` carries it out afterwards.
- **`log::error!` sends a report to the maintainers**, from debug builds too. For what goes wrong on a healthy phone, use `log::warn!`.
- **Old names:** `PolarBearApp` is from the first name of the project. A *guest* is Linux, but `Server::is_guest` means that another desktop runs in place of ours.

## Where to look

To find a button, search for its text. For a Wayland request such as `set_title`, search for `Request::SetTitle`. Java methods that nobody calls are called by their name in quotes, with `call_java`.

| Path | What |
|---|---|
| `src/android/main.rs`, `app/` | [Start and main loop](/docs/developer/inside/starting-up) |
| `src/android/proot/` | [Installing Linux](/docs/developer/inside/setting-up-linux), its user, desktops and apps to choose from |
| `src/android/desktop/mod.rs` | One turn of the desktop: `Desktop::idle`, and `Desktop::handle` for input |
| `render.rs`, `gpu.rs`, `frame_clock.rs`, `cursor.rs` in there | [Drawing](/docs/developer/inside/drawing-the-desktop) |
| `windows.rs`, `gestures.rs`, `keys.rs`, `typing.rs` | [Windows and input](/docs/developer/inside/handling-windows-and-input) |
| `session.rs`, `entries.rs`, `android_apps.rs` | The login shell, the lists of apps |
| `settings.rs`, `system.rs`, `menus.rs`, `pictures.rs` | What the user chose, battery and volume, menus, icons |
| `desktop/server/` | What Linux apps see: a file per topic of Wayland |
| `desktop/shell/` | [Bar, dock, launcher, title bars](/docs/developer/inside/building-the-shell) |
| `desktop/apps/` | [Files, Terminal, Settings](/docs/developer/inside/writing-our-own-apps) |
| `desktop/dbus/` | Notifications and menus of Linux apps |
| `src/android/external_display.rs`, `wireless_display.rs`, `src/core/wireless/` | [Other screens](/docs/developer/inside/using-other-screens) |
| `src/android/bridges.rs`, `shares.rs`, `clipboard.rs` | [What Linux and Android share](/docs/developer/inside/bridging-files-and-apps) |
| `src/android/sound.rs`, `accessibility.rs` | Sound, keys that Android would take |
| `src/android/java/`, `dex/` | The Java half, and the same compiled |
| `src/android/AndroidManifest.xml`, `res/` | What Android knows before the app runs |
| `src/core/config.rs` | Paths, the address of Arch Linux |
| `proot/`, `apk/` | [PRoot](/docs/developer/inside/running-linux-programs) and [the APK builder](/docs/developer/inside/packaging-the-app), each a package of its own |
| `assets/` | Setup page, fonts, icons |
| `src/bin/build_docs.rs`, `gh-pages/` | [Manuals and website](/docs/developer/writing-the-manuals) |
| `vscode-extension/` | The [editor extension and device tools](/docs/developer/running-and-debugging#device-tools) |

Most files say in their first line what they are for:

```sh
grep -rm1 '^//!' src/android proot/src
```

`cargo test --lib` runs the unit tests. Only `src/core/` has any, because the rest needs Android.
