---
title: Reading the logs
description: Save Local Desktop's logs with or without a computer, find out what they mean, and why the app or a program closed.
---

What the app and PRoot print is in Android's log. What a Linux app prints is in [a file of its own](#what-a-linux-app-prints). Attach them to your [bug report](https://github.com/localdesktop/localdesktop.github.io/issues), and look through them first: they can have names of your files in them.

## With a computer

Install `adb`: `brew install android-platform-tools`, `sudo pacman -S android-tools`, `sudo apt install adb`, or [from Google](https://developer.android.com/tools/adb). Turn on [USB debugging](/docs/developer/running-and-debugging#debug-with-f5), connect the phone, and make the error happen. Then:

```sh
APP_UID=$(adb shell pm list packages -U io.github.localdesktop | sed 's/.*uid://' | tr -d '\r')
adb logcat -d --uid=$APP_UID > logcat.txt
```

On Windows, run `adb logcat -d > logcat.txt`. That file also has the lines of all other apps.

Without `-d`, `adb` keeps printing new lines until you press Ctrl+C.

## Without one

[Logcat Reader](https://play.google.com/store/apps/details?id=com.dp.logcatapp) records the log on the phone. Its first start needs a computer once, and it shows what to do. The package name is `io.github.localdesktop`.

![Filter by package name](/img/logcat-filter.webp#step) ![Clear, then record](/img/logcat-start-capturing.webp#step) ![Stop, then share](/img/logcat-share.webp#step)

With Android 11 and newer, [Termux](https://termux.dev/) needs no computer at all. Put it next to **Developer options > Wireless debugging > Pair device with pairing code** in split screen, and take both ports from there:

```sh
pkg install android-tools
adb pair 127.0.0.1:<port of the code>
adb connect 127.0.0.1:<port of the page>
```

Then save the log as with a computer.

## What the tags mean

| Tag | What |
|---|---|
| `RustStdoutStderr` | Panics, PRoot, xwayland-satellite, and errors of search extensions and your own shortcuts |
| `localdesktop::...` | The app itself, the setup, **Apps** and PulseAudio |
| `Speaker`, `WirelessDisplay`, `ClipboardProvider` and so on | The Java class with this name |

`RustStdoutStderr` always has the level Info. A filter for warnings hides every panic.

Release builds log from Info up, debug builds everything.

## What a Linux app prints

Apps from the dock and from search print into `$XDG_RUNTIME_DIR/ID.log`. It starts again at 1 MB, and all of them are gone after a restart. If an app stops, **Details** in the notification opens it. From a computer, with a debug build:

```sh
adb shell "run-as io.github.localdesktop sh -c 'tail files/arch/run/user/*/firefox.log'"
```

## Words to look for

Start at the end of the log.

| Words | What happened |
|---|---|
| `panicked at` | Our Rust code failed, in this line |
| `Fatal signal` | Native code crashed |
| `Java failed at` | A call from Rust to Java failed, in this line of Rust |
| `Setup:` | A line of the setup |
| `PRoot support check` | Why this device can't run Linux |
| `PulseAudio ended` | No sound until you leave the app and come back. If Android killed it, it starts again by itself |
| `0x300e` | The GPU's driver gave up, and the desktop started it again |

## When it crashes or hangs

With the repository on your computer, one command finds panics, native crashes with their lines in the code, and Java exceptions:

```sh
node vscode-extension/bin/localdesktop.cjs crash_report
```

- **The whole desktop stands still:** `android_main` waits for something. [Attach the debugger](/docs/developer/running-and-debugging#debug-with-f5), pause, and look at the thread with `android_main` in its stack. If it is in `poll_events`, it only sleeps, and nobody woke it.
- **One app stands still:** start it from the terminal with [`WAYLAND_DEBUG=1`](/docs/developer/wayland/reading-protocols-and-logs#listening-in). If the last line is a request without an answer, look for it in `src/android/desktop/server/`. If there is none, [PRoot shows](/docs/developer/inside/running-linux-programs#looking-inside) the last system call.
- **An app doesn't start:** read [what it prints](#what-a-linux-app-prints). If it works on a PC, Android probably forbids something: look for `Operation not permitted` and `Function not implemented`.
- **"This device can't run Linux":** the app is on an SD card, or the system forbids `ptrace`. For anything else, open an issue with the line `PRoot support check`.

## When the app closes by itself

If there is no crash, Android ended the app. The reason is in Android's own lines, which a log of the app alone doesn't have:

```sh
adb logcat -d | grep -E 'Killing|lowmemorykiller'
```

- **`phantom process` or `excessive cpu`:** turn off [Android's process limit](/docs/user/getting-started#read-this-if-you-use-android-12-or-newer).
- **`lowmemorykiller`:** the memory was full. Close other apps.
- **Only in the background:** set Local Desktop to **Unrestricted**, under **App info > Battery**.
