---
title: Setting up Linux
description: What happens on the first start, from the download of Arch Linux to the user account, how it resumes after a crash, and how a new app version updates an old installation.
---

The APK contains no Linux. On the first start, the app downloads Arch Linux ARM, unpacks it into its own data folder, installs a desktop with `pacman`, Arch's package manager, and creates a user. That takes minutes, on a device that may lose its connection, turn off its screen or end the app at any moment. So much of `src/android/proot/setup.rs` isn't about installing, but about continuing after being cut short.

## What is missing decides

There is no flag that says "setup is done". `setup()` looks at what is there, on every start:

| Question | If not |
|---|---|
| Is there anything in `files/arch`? | Download and unpack |
| Are all packages of the desktop installed? | Install them |
| Is there a user, with a home folder? | Ask for a name and a password, and make the folder |

If nothing is missing, the app goes straight to the desktop, without the setup page. A flag could be wrong: set too early, or still set after the user removed something. Looking can't be. It has to be quick though, so `installed()` lists pacman's folder of records itself. Asking pacman would take a start of PRoot.

Before the first download, `is_supported()` starts a small Linux program from the APK through PRoot. If that fails, the user sees `unsupported.html` at once, not after a long download.

## Two things at the same time

A worker thread goes through the steps. Meanwhile the page asks its questions, and then shows the online user manual, so nobody has to watch a progress bar:

![On the page, the user chooses a desktop, creates an account, picks apps and then reads the manual. At the same time a worker thread downloads and unpacks Arch Linux, installs the packages and the account, and starts the desktop. The answers are taken between two runs of pacman.](/img/inside/setting-up-linux.svg)

The third step is where both sides meet, and it's a loop:

```rust
Step::Packages => loop {
    // Only between two runs of pacman, which writes the same files.
    let has_account = take_answers(r)?;
    if !desktop_installed() {
        r.start(i);
        install_packages(r, i)?;
    } else if has_account {
        break;
    } else {
        r.done(i);
        r.wait_for_answer();
    }
},
```

Packages bring users of their own, so pacman and we both write `/etc/passwd`. That's why the answers have to wait until pacman is done. If there is no answer yet when the installation starts, it takes the packages of our own desktop. Whoever chooses another one after that gets another round, with only what is missing.

The apps that the user picks don't install here, or the desktop would have to wait for them. `take_answers` only writes their names into `etc/localdesktop/apps`, right before it makes the account: once there is an account, nothing is asked anymore. [More about them below](#the-apps-that-setup-offers).

The last step writes our settings into Linux. It also starts the download of the user manual as a PDF, into the user's `Documents`, once and without a second try.

The bar at the bottom counts in expected seconds: `weight()` in `setup.rs` has one number per step, and for the packages it's replaced as soon as pacman says how much there is. If you add a step, measure it on a phone and give it an honest number.

## How the page and the app talk

The page is `assets/setup-progress.html`, a plain file without a framework, shown by `SetupWebView.java`. They exchange JSON over the [message channel](/docs/developer/inside/starting-up#setup-page-or-desktop) of the WebView:

| Direction | Message |
|---|---|
| Page to app | `"open"`, `"retry"`, a `desktop`, an `account` with name and password, or the `apps` |
| App to page | New lines of the log, or the whole state: steps, progress, choices, error |

The app always sends the **whole** state, never "step 2 is done now". The page can be opened again at any time and only has to draw what it gets. On our side, all of it goes through the `Reporter` in `setup/progress.rs`: a step calls `update`, `log` or `error`, and doesn't know that there is a page. While only the progress changes, the state is sent at most once every 120 ms.

`Message` in `progress.rs` lists what the page may say. It arrives on Android's main thread, so the `Reporter` only stores it and wakes the worker.

## Download and unpack

Three names in the app's `files` folder tell how far we got:

| Name | Meaning |
|---|---|
| `archlinux-fs.tar.xz.part` | The download was cut short. The next try asks the server only for the rest |
| `archlinux-fs.tar.xz` | The download is complete |
| `arch` | Arch Linux is complete |

**Every step writes under another name first, and renames at the end.** Renaming happens at once or not at all, so there is never a half `arch`. The archive is unpacked to `archlinux-aarch64`, and what an earlier try left there is deleted before. Before the rename there is a `sync`. Without it, a phone that turns off right after can keep the new name, but not what was in the files.

A download that breaks off is tried up to 5 times, with growing pauses. If the app was closed after the last byte but before the rename, there is no rest to ask for. The server then answers with the error 416, and `fetch` takes the file as complete. An archive that can't be unpacked is deleted, so "Try again" really starts over. Its address is `ARCH_FS_ARCHIVE` in `src/core/config.rs`.

`files/arch` is used as `/data/data/<package>/files/arch` wherever that path is valid. **Don't rename or move it**: hard links and other records in it contain this path, see [Hard links](/docs/developer/inside/running-linux-programs#hard-links).

## pacman under PRoot

`install_packages` runs one shell script as root. On a PC, `pacman -Syu` would do. Here each line has a story.

**A copy of pacman.** The archive is older than Arch's packages, so `-Syu` also upgrades pacman itself and its libraries. If Android ends the app right then, pacman is half new, doesn't start anymore, and can't repair itself. So the script copies pacman, its libraries and their loader to `/opt/localdesktop-pacman`, and runs that copy. It is deleted at the very end. That makes it a marker too: as long as it exists, `desktop_installed()` says no.

**A lock and half records.** A killed pacman leaves the lock file `db.lck`, and every later run would refuse to start. If the lock is there, `mend_package_records` cleans up before it removes it: a record without its list of files gets version `0-0`, so pacman installs that package again. This also runs at every start of the app, since users run pacman themselves, in an app that Android may end.

**Hooks that never ran.** Packages have hooks: small jobs after an installation, such as building the list of file types. pacman runs them last, so a killed run has installed the packages but not run their hooks, and the next one sees nothing to do. After a run was cut short, we install the packages with hooks once more.

**Downloads that are lost.** pacman uses a new download folder each time, and only finds packages outside of it. The script moves complete ones out, so nothing is downloaded twice.

**What we leave out.** Under PRoot, each new file costs a few stops of the program, so many small files are the worst case:

- `NoExtract` in `pacman.conf` skips 33,000 icons of the Breeze theme, which are in a library too, and some wallpapers.
- `--assume-installed qt6-webengine` tells pacman that this package is there. It's a whole browser engine, and only gets in through a chain of dependencies: the Share menu of Okular and Gwenview can use online accounts, and signing in to one needs a web page.

**A question nobody can answer.** Older versions of the app installed `pipewire-pulse`, which can't be next to PulseAudio. pacman asks whether it may replace it. `--noconfirm` answers this one with no, and then the installation stops. `--ask 4` makes it a yes.

**Packages that were held back.** Those versions also told pacman never to upgrade PipeWire, with `IgnorePkg` in `pacman.conf`. But Arch only supports upgrading everything together, and one package that stays behind can stop all others. So the script takes these names out of that line first.

**A key that everyone has.** pacman installs only what is signed with a key that it trusts, and it trusts every key that its own signing key vouches for. The archive comes with such a signing key, private half included. Everyone can download it, and could sign packages with it. So before the first package, `replace_known_key` makes a new keyring with `pacman-key`, in `gnupg.new`, and then puts it in the place of the old one. If you make a new archive, leave out `/etc/pacman.d/gnupg`. If it has one with another key, only a new name in `KNOWN_KEY` gets that replaced.

**The sandbox** needs no code, but only because of what is in the archive: `pacman.conf` says `DisableSandbox`, because pacman's sandbox for downloads relies on kernel features that we can't count on here. Keep that line in a new archive.

pacman prints no progress when it doesn't write to a terminal. `setup/pacman.rs` gets it from two sources: its lines, such as `installing okular...`, and the size of the download folder, which a second thread measures every 250 ms.

## Which packages

- `PACKAGES` in `setup.rs` is for every desktop: Firefox, `sudo`, PulseAudio, Xwayland with `xwayland-satellite` (for X11 apps), the portal (for file dialogs) and a few small ones. Phones whose GPU Linux can use get `GPU_PACKAGE` as well.
- `DESKTOPS` in `desktops.rs` has the rest. Our own desktop needs no packages, since it is part of the app. It gets some of KDE's apps: Kate, Okular, Gwenview, Ark and KCalc. The others get their panel, their window manager and their apps, and [run in a window of their own](/docs/developer/inside/drawing-the-desktop#other-desktops).
- `REMOVABLE` lists the apps that a user may uninstall. `missing_packages` leaves out those that were there before, which it reads in pacman's log, `/var/log/pacman.log`. So they come with the first choice of a desktop, but not again. **A removed app that isn't in this list comes back**: the next start finds a package missing, and shows the setup page.

The choice is a small file, `etc/localdesktop/desktop`, and counts from the next start. If another desktop ends within a minute, the choice goes back to ours, so nobody is locked out.

## Adding a desktop

Add an entry to `DESKTOPS`: its packages, the size of the download for the page, its environment variables, and the script that starts it. The page and Android's settings read that list.

The script runs in the shell of the session, after `TOOLS`. These are functions that most desktops need:

| Function | What it does |
|---|---|
| `x11` | Starts an X server as large as the screen, for desktops that don't know Wayland |
| `without_gpu` | Makes OpenGL draw with the CPU, for desktops that draw all windows with it |
| `write FILE` | Writes a file into a folder that comes before `/etc/xdg` and `/usr/share` |
| `gsettings_defaults` | The same for settings of GTK desktops |

Both ways of writing settings are only defaults, so what the user changes wins. `$DPI` and `$scale` have the size of the screen. Every GTK desktop also has its own database of settings, because they would change each other's fonts and sizes.

Then test what usually goes wrong:

- **Turn the screen**, upright and sideways, more than once. Some desktops restore the resolution they had before, and MATE had to be told not to. Cinnamon isn't in the list for this reason: it takes the first resolution that Xwayland offers, which is 5120 x 2880.
- **Count the processes** with `ps`. Android 12 and newer end apps with more than 32. `TOOLS` turns off some that have nothing to do on Android.
- **Search the log for what it misses.** There is no systemd, no system bus and no `logind`. The session bus takes the place of the system bus, since many programs only need an answer.
- **Switch to our desktop and back.** Both share the home folder. Icons on one desktop, or colors for one toolkit, must not show up in the other.

## The apps that setup offers

`APPS` in `apps.rs` has a name, the size of the download and a short script for each. `install_picks` runs the scripts in a thread that starts with the session, one after the other, and shows notifications over D-Bus, so it works the same on every desktop. The app sends those itself (`notify` in `desktop/dbus/mod.rs`): the bus refuses programs from [another PRoot](/docs/developer/inside/running-linux-programs#several-proots-at-once). An app leaves `etc/localdesktop/apps` once its script has ended, so if Android ends us in the middle, the next start tries that app again. One that fails also leaves the list, or it would fail again at every start.

The scripts run as root, after `TOOLS` in the same file:

| Function | What it does |
|---|---|
| `get` | Installs packages from Arch's repositories |
| `aur` | Builds a package from the AUR and installs it |
| `pacman` | Asks no questions, and overwrites files that nobody owns. An installation that was cut short leaves such files, and pacman would refuse to continue. Scripts of others that run in here get this one too |

`makepkg` refuses to run as root, and `sudo` would ask for a password that we don't have. So `aur` does what `paru` would, in three parts: root installs what the package needs, the user builds it, and root installs the result.

To try a script, write its `id` into that file and restart the app:

```sh
adb shell "run-as io.github.localdesktop sh -c 'echo opencode > files/arch/etc/localdesktop/apps'"
```

## The user and the password

`account.rs` finds the user the same way as everything else, by looking: the first normal user in `/etc/passwd` who can log in. The archive comes with a user called `alarm`, whose password is known to everyone, so that one doesn't count and is deleted.

`create` gives the new user a shell that refuses logins, sets the password, and changes the shell to `bash` last. If it's cut short, that user doesn't count either, and the page asks again.

**We never store the password.** It goes from the page through memory into the standard input of `chpasswd`. Never put it into a command's arguments: every program can read those. What stays is the hash that Linux keeps in `/etc/shadow`. Nothing logs it either. Root gets the same password, so `su` works like `sudo`.

Rust code writes into `files/arch` past PRoot, so it has to [record owners](/docs/developer/inside/running-linux-programs#root-without-root) itself. `write_file` and `own` do that.

## What is written at every start

`apply_fixes()` runs at every start, also when nothing had to be installed. Everything in it is written again if it's missing or different, so it reaches old installations too, and survives what the user or an upgrade did to it:

| What | Why |
|---|---|
| `/etc/profile.d/localdesktop.sh` | The variables every program needs to find the desktop, the sound and D-Bus |
| `/usr/local/bin/bwrap`, `chromium` and `chatgpt` | Stand-ins for programs whose sandbox [can't work here](/docs/developer/inside/running-linux-programs#what-doesnt-work). `bwrap` only starts the program, the other two add `--no-sandbox` and choose Wayland |
| Firefox's settings | Its sandbox off for the same reason, and its menu in our bar |
| `/etc/localtime` | Android's time zone. After a trip it's right at the next start |
| `/etc/fonts/conf.d/10-localdesktop.conf` | Linux apps use Android's fonts, which cover nearly every script |
| The mode of `/etc/passwd` and `/etc/group` | Versions up to 3.3.0 left them unreadable for the user, and then neither D-Bus nor the Terminal starts |
| `/etc/machine-id` | An ID of the installation, which D-Bus needs. A valid one is kept |
| `/etc/sudoers.d/localdesktop` | The user may use `sudo`, with the password |
| Settings for the portal, Kate and KDE's wallet | File dialogs come from GTK, Kate gives its menus to our bar, and no app asks for a second password |

The language is `C.UTF-8`, set in `arch()` in `process.rs`. It needs no generated files, and handles all characters. For translated apps, generate a locale with `locale-gen` as on any Arch Linux, but then put `export LANG=de_DE.UTF-8` (or yours) into a file in `/etc/profile.d/` whose name ends in `.sh`. Arch's usual place, `/etc/locale.conf`, is only read if `LANG` isn't set yet.

**On a normal start, `apply_fixes` runs on the `android_main` thread, before the desktop appears. Keep it to small files.** Anything slow goes to a thread in `session.rs`: that is where pacman's key is replaced.

## When the app is updated

There is no version number of the installation, and no list of migrations. Each part notices by itself:

- Files from `apply_fixes` are compared and replaced, and so is the [key that everyone has](#pacman-under-proot).
- A new name in `PACKAGES` makes the installation incomplete. **Every user then sees the setup page at the next start, and gets a full upgrade of Arch**, because Arch doesn't support upgrading only some of the packages. That is the right thing for a package the desktop can't do without, and too much for a nice app.
- If a file is no longer wanted, stop writing it *and* add it to `remove_leftovers`. Otherwise it stays forever on old installations.
- Older versions ran the desktop as root. `move_in` turns root's home folder into the user's, and renames it last, so it can be repeated.

## When something fails

| What happened | What the next try does |
|---|---|
| No connection during the download | Continues the file |
| The app was closed while unpacking | Unpacks again, from the archive |
| No connection during pacman | Up to 3 tries. Keeps complete packages |
| The app was closed during pacman | Repairs the records, continues, runs the hooks |
| The packages of a desktop can't be installed | The page also lets the user choose another desktop |
| Linux refuses the name | The form opens again and shows why |
| Our code panics | The same as an error: the page shows it, with "Try again" |

So a new step must be able to run twice. Ask of every line: what if the app is gone right after this one? Write under another name and rename, or do the thing that marks success last.

## Watching and testing it

The page has a "Log" button. The same lines are in `files/setup.log`, where errors start with `!`, and in the logs with `Setup:` in front:

```sh
adb shell run-as io.github.localdesktop cat files/setup.log
node vscode-extension/bin/localdesktop.cjs logcat --since launch
```

`run-as` needs a debug build. The file is started anew whenever the setup page opens.

To test the package step alone, remove a small package that isn't in `REMOVABLE`, with `sudo pacman -Rdd xdg-utils` (`-dd` because others depend on it). Then end the app with `adb shell am force-stop io.github.localdesktop` and open it: setup only looks when the process starts.

To test a whole first start, use an emulator or a spare phone. **Never uninstall the app or clear its data on a phone that somebody uses: that deletes their Linux with all files.** If it has to be that phone, and it has room for two installations, put the old one aside:

```sh
P=io.github.localdesktop
adb shell am force-stop $P
adb shell run-as $P mv files/arch files/arch.mine
```

Now open the app, and it starts from nothing. The desktop's settings are new too, because they are in the user's home. To go back:

```sh
adb shell am force-stop $P
adb shell run-as $P mv files/arch files/arch.test
adb shell run-as $P mv files/arch.mine files/arch
```

Look with `adb shell run-as $P ls files` before each `mv`: if the new name exists already, `mv` puts the folder inside of it. The old installation only works under the name `arch`. When it runs again, delete `arch.test`, after a `chmod -R u+w`, because some of its folders are read-only.

To see how setup resumes, call `am force-stop` in the middle of a step and open the app again.

## Where to look

| File | What |
|---|---|
| `src/android/proot/setup.rs` | The steps, the packages, and everything that is written into Linux |
| `src/android/proot/setup/progress.rs` | `Reporter`: the state, the log, and the messages from the page |
| `src/android/proot/setup/pacman.rs` | Understands pacman's output |
| `src/android/proot/desktops.rs` | The desktops to choose from |
| `src/android/proot/apps.rs` | The apps that setup offers, and how they install |
| `src/android/proot/account.rs` | The user, the passwords, and the owners of files |
| `src/android/proot/process.rs` | `arch()`, the language, and the test if a phone can run PRoot |
| `src/android/desktop/session.rs` | The login shell that comes after setup |
| `src/android/java/io/github/localdesktop/SetupWebView.java` | The dialog with the page, and its channel |
| `assets/setup-progress.html` | The page |
| `src/core/config.rs` | The address of the archive, and the path of Arch |
