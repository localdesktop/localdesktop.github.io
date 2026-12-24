---
title: Understanding the architecture
description: A map of Local Desktop, with its parts, what runs in which process, where Android and Linux meet, and the rules that shaped everything.
---

Local Desktop is one Android app with two jobs. It runs Arch Linux ARM on the phone without root, and it is the desktop on which the Linux apps appear. This page shows which parts there are, how they talk to each other, and why they are built the way they are.

![Linux apps draw through the android_main thread, which sends them input, gets events from Android and shows frames on the screen. It also sends commands to a login shell that starts the apps. PulseAudio sends its sound through a pipe to the Speaker thread, which plays it.](/img/inside/architecture.svg)

## The two halves

**Linux runs on Android's own kernel.** There is no virtual machine and no emulator. The programs of Arch Linux are files in the app's data folder, and PRoot, a program of ours, starts them and stays in between: when a program opens `/etc/passwd`, PRoot makes the kernel open the one in our folder. To the program it looks like a normal Linux where it can even be root.

**The app is the desktop.** On most Linux systems the compositor (the program that puts all windows on the screen), the panel, the terminal and the file manager are separate programs. Here they are Rust code in the app, on one thread. Linux apps connect to it with Wayland, the language that apps and compositors speak on Linux. For apps that only know X11, [a helper in Linux](/docs/developer/inside/drawing-the-desktop#x11-apps) translates.

The user can also choose another desktop, such as KDE Plasma or GNOME. Then all of that desktop runs in Linux, and is a single window that fills the screen.

## The parts

| Part | Where | Read more |
|---|---|---|
| Start, main loop, Android's events | `src/android/main.rs`, `src/android/app/` | [Starting up](/docs/developer/inside/starting-up) |
| Installing and repairing Arch Linux | `src/android/proot/` | [Setting up Linux](/docs/developer/inside/setting-up-linux) |
| Running programs without root | `proot/` | [Running Linux programs](/docs/developer/inside/running-linux-programs) |
| Compositor and drawing | `src/android/desktop/server/`, `render.rs` | [Drawing the desktop](/docs/developer/inside/drawing-the-desktop) |
| Windows, touch, mouse and keyboard | `src/android/desktop/windows.rs`, `gestures.rs`, `typing.rs` | [Handling windows and input](/docs/developer/inside/handling-windows-and-input) |
| Bar, dock, launcher, notifications | `src/android/desktop/shell/` | [Building the shell](/docs/developer/inside/building-the-shell) |
| Files, Terminal and Settings | `src/android/desktop/apps/` | [Writing our own apps](/docs/developer/inside/writing-our-own-apps) |
| Monitors and the wireless display | `external_display.rs`, `wireless_display.rs`, `src/core/wireless/` | [Using other screens](/docs/developer/inside/using-other-screens) |
| Sound | `src/android/sound.rs`, `Speaker.java` | [Bridging sound to Android](/docs/developer/bridging-sound-to-android) |
| The APK and its builder | `apk/` | [Packaging the app](/docs/developer/inside/packaging-the-app) |

New to Wayland? The guide starts [from a key press to a pixel](/docs/developer/wayland/from-a-key-press-to-a-pixel) and ends with [building a compositor](/docs/developer/wayland/building-a-compositor), with ours as the example. To find your way around the files, continue with [Reading the code](/docs/developer/reading-the-code).

## One start, in two phases

Our code starts in `android_main`, on a thread of its own. What follows has two phases:

1. **Setup** decides what this run shows. If Linux, its packages and the user are there, it is the desktop. If not, it is the setup page, or a page that says that PRoot doesn't work on this phone. `setup` doesn't wait for the installation, but starts it on another thread and returns.
2. **Run** is the main loop. It hands events to whichever of the two is active, and sleeps in between. When the setup is done, the desktop replaces the page without a restart.

## What runs in which process

| Process | What it does |
|---|---|
| `io.github.localdesktop` | The desktop: `android_main`, Android's main thread with our few Java classes, and workers for everything slow |
| `io.github.localdesktop:settings` | The settings in Android's App info. They still open when the desktop is stuck, and can restart it |
| `libproot_rs.so` | PRoot. One for everything the user starts, one for PulseAudio, and more for a while, such as for `pacman` during setup |
| Firefox, `bash`, `pacman` and all others | Linux programs. Each is an ordinary process, started and watched by its PRoot |

`node vscode-extension/bin/localdesktop.cjs app_status` lists them on a connected phone.

To Android they all are the same app, with the same user id and the same permissions. So a Linux program can do what the app may do, and nothing more. When Android stops the app, Linux is gone too. And Android counts them: version 12 and newer end processes of apps that have [too many](/docs/developer/bug-cheat-sheet/random-crashes#when-android-killed-it).

## Where the two halves meet

The app and Linux are separate processes, so everything between them goes through a file, a socket or a pipe. The paths here are those in Linux. On the phone, they are below `files/arch` in the app's data folder, except for `/dev`, which is Android's own.

| Where | What goes through |
|---|---|
| `/run/user/<uid>/wayland-0` | Wayland: pictures of windows, input, the clipboard |
| `/run/user/<uid>/bus` | D-Bus: notifications, the menus of apps, "show this in its folder" |
| The input of a login shell | The commands that start apps, written by `run` in `src/android/desktop/session.rs` |
| `/dev/pts/<number>` | What you type in our terminal, and what programs print there |
| `/tmp/localdesktop-sound` | Sound, mixed by PulseAudio |
| The files themselves | The setup and the file manager read and write them directly, without PRoot |

The last row has a trap. PRoot remembers owners and hard links in files of its own, next to the real ones, and code that goes around PRoot has to respect them. That is why `write_file` in `src/android/proot/setup.rs` and the file manager use the helpers in `account.rs` next to it.

## The rules that shaped everything

If a piece of code looks more complicated than it should be, the reason is often one of these:

- **No root.** The app works on a phone as it was bought. Real mounts and `chroot` are out, so PRoot has to imitate them.
- **Android only starts programs that came with the APK.** That is why PRoot and its loader are packaged as if they were libraries, and why nothing that we download can be started directly. The loader maps Linux programs into memory instead.
- **Android may end us at any time**, without a word. There is no clean exit to rely on. What matters is on disk before we go on, the setup continues where it stopped, and leftovers are cleaned up at the next start.
- **One thread draws, so it must not wait.** One slow call on `android_main` freezes the whole desktop. Reading a small file such as the settings is fine. Waiting for a Linux program, the network or Android's main thread isn't: that belongs on another thread, which reports back when it is done.
- **It runs on a battery.** If nothing changes, nothing is drawn and no sound is played, and the main loop sleeps. The clock wakes it once a minute. Don't add a timer that looks for changes, let the change wake the loop.
- **The kernel is Android's.** It blocks what sandboxes need, hides some files in `/proc`, and has GPU devices that the drivers of Arch Linux don't know. So there are a stand-in for the sandbox tool `bwrap`, made-up files, and a [translator for the GPU](/docs/developer/inside/running-linux-programs#the-gpu).
- **Linux belongs to the user.** Updates of the app meet installations of any age, with other packages and changed files. So `apply_fixes` in `src/android/proot/setup.rs` brings our own files in Linux up to date at every start, and what PRoot stores on disk keeps its format.
- **Everybody can build it.** `cargo apk` needs Rust and the Android NDK, and in Termux on a phone only Rust. That is why the builder is ours, and why the compiled Java code is in the repository.

## What is ours, and what isn't

Ours are PRoot, the compositor, the shell, the three apps, the D-Bus service, the main loop and the APK builder. Most of them replaced a ready-made program or library that needed more workarounds than it saved work.

Libraries do the parts where we have nothing to add: `wayland-server` reads and writes Wayland's messages, egui draws text and buttons, `alacritty_terminal` understands what terminal programs print, `kbvm` knows keyboard layouts, and `str0m` speaks WebRTC to the browser.

From Arch Linux come `dbus-daemon`, PulseAudio, Xwayland, xwayland-satellite, the portal for file dialogs, and of course the apps. They are normal packages, so `pacman -Syu` updates them, and a new version can behave differently from the one you tested.
