---
title: Setting up Linux
description: How the first start downloads and installs Arch Linux, how it continues after being cut off, and how to add a desktop or an app.
---

The APK contains no Linux. The first start downloads Arch Linux ARM, installs a desktop with `pacman` and creates a user. Android can end the app in the middle of each step, and the next start continues there.

![The first start, on the page and behind it](/img/inside/setting-up-linux.svg)

## What is missing decides

No flag says that setup is done. `setup()` looks, at every start:

| Is there | If not |
|---|---|
| Anything in `files/arch` | Test PRoot with `is_supported()`, then download and unpack |
| Every package, and no `/opt/localdesktop-pacman` | Install |
| A user with a home folder | Ask for a name and a password |

With all three, the desktop opens without the page.

## Download and unpack

Each step writes under another name and renames at the end, so a file with its final name is complete:

| In the app's `files` | Meaning |
|---|---|
| `archlinux-fs.tar.xz.part` | The next try asks the server for the rest |
| `archlinux-fs.tar.xz` | Downloaded |
| `archlinux-aarch64` | Half unpacked. The next try starts over |
| `arch` | Complete |

## Which packages

| List | What |
|---|---|
| `PACKAGES` in `setup.rs` | For every desktop: Firefox, `sudo`, PulseAudio, Xwayland, the portal for file dialogs |
| `GPU_PACKAGE` | For phones whose [GPU Linux can use](/docs/developer/inside/drawing-the-desktop#apps-that-use-the-gpu) |
| `DESKTOPS` in `desktops.rs` | For one desktop |
| `REMOVABLE` | Those that a user may uninstall. All others come back at the next start |

## Adding a desktop or an app

**A desktop** is an entry in `DESKTOPS`: packages, size of the download, environment and the script that starts it. The setup page and Android's App info read the list. Scripts can use:

| Function | What it does |
|---|---|
| `x11` | Starts an X server as large as the screen |
| `write FILE` | Writes default settings, in front of `/etc/xdg` and `/usr/share` |
| `gsettings_defaults` | The same for GTK desktops |

There is no systemd, no `logind` and no system bus. To test it, turn the screen a few times, count the processes for [Android's limit](/docs/user/getting-started#read-this-if-you-use-android-12-or-newer), and change to our desktop and back: both use the same home folder.

<!-- part: applist -->

## Written at every start

`apply_fixes()` puts back what is missing or different, so it reaches old installations too:

| What | Why |
|---|---|
| `/etc/profile.d/localdesktop.sh` | Variables for the desktop, sound and D-Bus |
| `bwrap`, `chromium`, `chatgpt` in `/usr/local/bin` | [Sandboxes can't work](/docs/developer/inside/running-linux-programs#what-doesnt-work) |
| Firefox's settings | The same, and its menu in our bar |
| `/etc/localtime` | Android's time zone |
| `/etc/fonts/conf.d/10-localdesktop.conf` | Android's fonts, which cover nearly every script |
| `/etc/sudoers.d/localdesktop` | `sudo`, with the password |
| Settings of the portal, Kate and KWallet | File dialogs, menus in our bar, no second password |

## When something fails

| What | The next try |
|---|---|
| No connection | Continues. Downloads have 5 tries, pacman 3 |
| The app ended during pacman | Repairs its records, installs the rest, runs the hooks again |
| A desktop can't be installed | The page also offers the others |

pacman upgrades itself too, and half new it can't start. So a copy does the work, `/opt/localdesktop-pacman`, until everything is installed. It runs behind `stdbuf -oL`, or its lines would arrive in blocks and the progress would stand still.

The log is behind the **Log** button, in logcat as `Setup:`, and in a file:

```sh
adb shell run-as io.github.localdesktop cat files/setup.log
```

## Testing it without uninstalling

**Never clear the data of a phone that somebody uses.** For the packages alone, run `sudo pacman -Rdd xdg-utils` in the terminal, and open the app again after:

```sh
adb shell am force-stop io.github.localdesktop
```

For a whole first start, use an emulator, or put Linux aside, with a debug build:

```sh
P=io.github.localdesktop
adb shell am force-stop $P
adb shell run-as $P mv files/arch files/arch.mine
# Open the app and test. Then go back:
adb shell am force-stop $P
adb shell run-as $P mv files/arch files/arch.test
adb shell run-as $P mv files/arch.mine files/arch
```

Before each `mv`, the new name must be free. Linux only works under the name `arch`: [links in it](/docs/developer/inside/running-linux-programs#hard-links) contain the path.

## Traps

- **Every step can run twice.** Do last what marks it as done.
- **A new name in `PACKAGES` shows everybody the setup page**, with a full upgrade of Arch.
- **`apply_fixes` runs on `android_main`**, before the desktop appears. Only small files. The rest belongs on a thread in `session.rs`.
- **A file that is no longer written stays** on every phone, until it is in `remove_leftovers`.
- **Use `write_file` and `own` for files in Linux.** They [record the owner](/docs/developer/inside/running-linux-programs#root-without-root).
- **The password only goes through standard input.** Every program can read arguments.
- **An archive of your own** needs `DisableSandbox` in `pacman.conf`, and no `/etc/pacman.d/gnupg`: everybody could sign packages with the key in it.

## Where to look

| File in `src/android/proot/` | What |
|---|---|
| `setup.rs` | The steps, the packages, what is written into Linux |
| `setup/progress.rs`, `setup/pacman.rs` | What the page shows, and how far pacman is |
| `desktops.rs`, `apps.rs`, `account.rs` | Desktops, apps, the user |
| `process.rs` | `arch()`, and the test of PRoot |

The page is `assets/setup-progress.html`. The address of the archive is in `src/core/config.rs`.
