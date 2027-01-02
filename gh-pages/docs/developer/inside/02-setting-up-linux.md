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
| Every package, and no install that was cut off | Install |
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
| `PACKAGES` in `setup.rs` | For every desktop: `sudo`, PulseAudio, Xwayland, the portals |
| `LATER` | Those of `PACKAGES` that old installations get behind the desktop, as **Updates** |
| `GPU_PACKAGE` | For phones whose [GPU Linux can use](/docs/developer/inside/drawing-the-desktop#apps-that-use-the-gpu) |
| `REMOVABLE` | Those that a user may uninstall. All others come back at the next start |
| `DESKTOPS` in `desktops.rs` | For one desktop |
| `APPS` in `apps.rs` | What the setup page and **Apps** in Settings offer |

## Adding a desktop

An entry in `DESKTOPS`: packages, size of the download, environment and the script that starts it. The setup page and Android's App info read the list. Scripts can use:

| Function | What it does |
|---|---|
| `x11` | Starts an X server as large as the screen |
| `write FILE` | Writes default settings, in front of `/etc/xdg` and `/usr/share` |
| `gsettings_defaults` | The same for GTK desktops |

There is no systemd, no `logind` and no system bus. To test it, turn the screen a few times, count the processes for [Android's limit](/docs/user/getting-started#read-this-if-you-use-android-12-or-newer), and change to our desktop and back: both use the same home folder.

## Adding an app

A line in `APPS`: package, name, purpose, megabytes that a fresh setup downloads.

```rust
get("inkscape", "Inkscape", "Drawings", 78),
aur("claude-code", "Claude Code", "Terminal", 351),
```

One that needs more has an `install` script, run as root with `$user`, `$id`, `$language`, `$country` and:

| Function | What it does |
|---|---|
| `get PACKAGE...` | Upgrades Arch, then installs from Arch Linux ARM |
| `aur PACKAGE` | Builds one from the AUR as the user, installs it as root |
| `upgrade PACKAGE...` | Upgrades Arch, and installs these with it |
| `first PACKAGE...` | Prints the first that exists, for names with a language in them |
| `pack NAME VERSION ABOUT CONFIG PACKAGE...` | Makes the folder `files` a package that needs these. For what has none, such as Nix: pacman then knows it, and runs the `.INSTALL` in there when it goes |
| `pacman` | Asks nothing, and replaces files that a try left behind |
| `echo '==> Downloading'` | Shows the progress of a download that isn't pacman's |

Longer scripts are files in `proot/apps/`.

Try it, with a debug build:

```sh
P=io.github.localdesktop
adb shell am force-stop $P
adb shell "run-as $P sh -c 'echo inkscape > files/arch/etc/localdesktop/apps'"
# Open the app and wait for "Inkscape is ready". Then open Inkscape.
```

## Written at every start

`apply_fixes()` puts back what is missing or different, so it reaches old installations too:

| What | Why |
|---|---|
| `/etc/profile.d/localdesktop.sh` | Variables for the desktop, sound, D-Bus, SSH and Fcitx |
| Firefox's settings | Its menu in our bar |
| `/etc/localtime` | Android's time zone |
| `/etc/fonts/conf.d/10-localdesktop.conf` | The font of Android's apps |
| `/etc/pam.d/localdesktop-sudo`, then `/etc/sudoers.d/localdesktop` | `sudo`, with the phone's lock or the password |
| `/etc/ssh/ssh_config.d/localdesktop.conf` | SSH asks for a passphrase once |
| Settings of Kate and KWallet | Menus in our bar, no second password |

Others write their own:

| What | From | Why |
|---|---|---|
| `/etc/resolv.conf` | `bridges.rs` | Android's name servers, again with every change of the network. One that the user wrote stays |
| `lp` and `lpr` in `/usr/local/bin`, `/etc/cups/ppd/Android.ppd` | `printing.rs` | [Printing](/docs/developer/inside/bridging-files-and-apps#printing), without CUPS |
| `org.a11y.Bus.service` for D-Bus | `desktop/session.rs` | Without Orca, no bus for screen readers: it takes three processes. Firefox prints that it failed |
| Settings of the portals | `desktop/dbus/` | File dialogs, and [sharing the screen](/docs/developer/inside/bridging-sound-and-camera#sharing-the-screen) |

## When something fails

| What | The next try |
|---|---|
| No connection | Continues. Downloads have 5 tries, pacman 3 |
| The app ended during pacman | Repairs its records, installs the rest, runs the hooks again |
| A desktop can't be installed | The page also offers the others |
| An app can't be installed | At once. After the second error it leaves the queue |

pacman upgrades itself too, and half new it can't start. So a copy does the work, `/opt/localdesktop-pacman`, until everything is installed. If the queue of **Apps** made it, the next start opens the desktop and the queue goes on.

The setup's log is behind the **Log** button, in logcat as `Setup:`, and in a file. That of the queue is only in logcat.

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

For another language, since Android 13:

```sh
adb shell cmd locale set-app-locales io.github.localdesktop --user 0 --locales de-DE
```

## Traps

- **Every step can run twice.** Do last what marks it as done.
- **A new name in `PACKAGES` shows everybody the setup page**, with a full upgrade of Arch, unless it is in `LATER` too.
- **Only change packages through `apps::add`.** It waits for a pacman in the terminal, and finishes what was cut off.
- **Never run `pacman -Sy` on the real databases.** The next app would get libraries that don't fit. `updates()` has its own.
- **A changed `id` in `APPS`** drops the app for whoever still waits for it.
- **`apply_fixes` runs on `android_main`**, before the desktop appears. Only small files. The rest belongs on a thread in `session.rs`.
- **A file that is no longer written stays** on every phone, until it is in `remove_leftovers`.
- **Use `write_file` and `own` for files in Linux.** They [record the owner](/docs/developer/inside/running-linux-programs#root-without-root).
- **The password only goes through standard input.** Every program can read arguments.
- **Without `localdesktop-sudo`, nobody can use `sudo`.** Write it before `sudoers.d` names it.
- **`LANG` in the profile** makes Arch ignore the user's `~/.config/locale.conf`.
- **A locale that isn't in `/etc/locale.gen`** is gone after an update of glibc.
- **An archive of your own** needs `DisableSandbox` in `pacman.conf`, and no `/etc/pacman.d/gnupg`: everybody could sign packages with the key in it.

## What doesn't work

- **The phone's lock** for `sudo -S`, without a terminal, or behind another app.
- **Protection from the user's own programs:** they can write the answer for `sudo` through `/proc`.
- **Knowing what has a window:** no database says it. `packages.rs` guesses from dependencies.

## Where to look

| File in `src/android/` | What |
|---|---|
| `proot/setup.rs` | The steps, the packages, what is written into Linux |
| `proot/setup/progress.rs` | What the page shows |
| `proot/setup/pacman.rs` | Runs pacman for the setup and the queue, and reads how far it is |
| `proot/desktops.rs`, `apps.rs`, `account.rs` | Desktops, apps and their queue, the user |
| `proot/packages.rs` | What is installed, what there is, what is new |
| `device_lock.rs`, `DeviceLock.java` | The phone's lock, for `sudo` and new passwords |
| `desktop/language.rs` | From Android's language to a locale |

The page is `assets/setup-progress.html`. The address of the archive is in `src/core/config.rs`.
