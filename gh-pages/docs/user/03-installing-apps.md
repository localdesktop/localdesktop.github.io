---
title: Installing apps
description: Install, update and remove Linux apps in Local Desktop with pacman, find packages for ARM, and build community packages from the AUR with paru.
---

Local Desktop runs Arch Linux ARM, so you install software the Arch way: you type one command in the Terminal, and `pacman`, the package manager, downloads the app with everything it needs.

Open the **Terminal** from the dock, and keep reading.

## Install an app

```bash
sudo pacman -Syu gimp
```

Type your password when it asks. Nothing appears while you type, that's normal. Then press **Enter** to accept what pacman wants to do. It updates the whole system first, and then installs GIMP.

You can install several apps in one go:

```bash
sudo pacman -Syu gimp libreoffice-fresh chromium
```

Always install with `-Syu`, not just `-S`. The list of packages on your phone goes out of date within days, and then a plain `-S` fails with `404`, or installs an app that doesn't fit the rest of the system.

## Open it

A new app is in **Applications**, the first button in the dock, as soon as pacman is done. Type a part of its name to find it.

To keep it in the dock, touch and hold it (or right click), then choose **Keep in dock**.

![GIMP in Applications, with Keep in dock in its menu](/img/applications.webp#boxed)

## Find an app

```bash
pacman -Ss office
```

This searches the names and descriptions of every package. Results are listed as `repository/name version`, for example `extra/libreoffice-fresh`. Install it with the name after the slash.

You can also browse the [Arch Linux ARM package list](https://archlinuxarm.org/packages) in a browser. Choose **aarch64** as the architecture.

## Update everything

```bash
sudo pacman -Syu
```

The same command without a package name. Run it every week or two. Local Desktop doesn't update Linux by itself.

## Remove an app

```bash
sudo pacman -Rns gimp
```

`-Rns` removes the app, everything that only this app needed, and its system-wide settings. Your own files and the settings in your home folder stay.

The apps that came with Local Desktop can go too: `kate`, `okular`, `gwenview`, `ark`, `kcalc` and `firefox`. They don't come back by themselves.

## Choose the app that opens a file

Tap a file in **Files** to open it. With a mouse, click it twice. For another app, touch and hold the file (or right click), then choose **Open with**.

To use that app every time, name it in the Terminal. For example, this opens all PNG pictures with GIMP:

```bash
xdg-mime default gimp.desktop image/png
```

The names of your apps are in `/usr/share/applications`.

## Free up space

pacman keeps every package it downloads. Over time, that can take gigabytes. Delete them with this command, and answer `y` to both questions:

```bash
sudo pacman -Scc
```

To see which installed packages are the biggest:

```bash
pacman -Qi | awk '/^Name/{n=$3} /^Installed Size/{print $4$5, n}' | sort -h | tail -15
```

## Why can't I find an app?

Arch Linux ARM builds most of what Arch Linux has, but a few groups of apps are missing:

- **Apps only made for PCs.** Spotify, Steam, Discord and most commercial games only exist for x86_64 processors. Your phone has an ARM processor (aarch64), so they can't run. Look for an alternative, like the web version of Spotify or Discord in Firefox.
- **Apps that are not open source.** The official repositories only carry software that can be shared freely. Many of those are in the AUR instead, see below.
- **Apps that need Flatpak or Snap.** Both need Linux features that Android doesn't give to apps, so they don't work in Local Desktop.

## The AUR

The **AUR** (Arch User Repository) is a collection of build scripts written by the community. Instead of a ready package, you download a script, and your phone builds the package from it. It has thousands of apps that are not in the official repositories, Google Chrome and Visual Studio Code for example.

AUR packages are not checked by anyone. Before you install one, look at its page on [aur.archlinux.org](https://aur.archlinux.org): who maintains it, when it was updated, and what other people say in the comments.

### Set up paru

The easiest way to use the AUR is a helper like `paru`. If you unticked it during setup:

1. Install the build tools:

   ```bash
   sudo pacman -Syu --needed git base-devel
   ```

2. Install paru itself, which is in the AUR too:

   ```bash
   git clone https://aur.archlinux.org/paru-bin.git
   cd paru-bin
   makepkg -si
   ```

### Install from the AUR

```bash
paru -S visual-studio-code-bin
```

Don't put `sudo` in front of it. paru shows you the build script (press `q` to close it), and asks for your password when it needs it. When it's done, the app is in **Applications** like any other. `paru` alone updates both your official packages and your AUR packages.

Many AUR packages are only made for x86_64. On the package page, check that **Architecture** lists `aarch64` (or `any`) before you try.

## The apps that setup offers

If you skipped them, or want another one later:

| App | Install | Update |
|---|---|---|
| paru | [Set up paru](#set-up-paru) | `paru` |
| RS Code | [See its page](/docs/user/app-compatibility/vs-code-in-rust) | The same way |
| Claude Desktop | `paru -S claude-desktop` | `paru` |
| Codex | See below | `sudo pacman -Syu` |
| Antigravity | `paru -S antigravity` | `paru` |
| OpenCode | `paru -S opencode-desktop-bin` | `paru` |

Codex is part of the ChatGPT app, so look for **ChatGPT** in Applications. OpenAI's installer adds their own package repository, so pacman keeps the app up to date:

```bash
curl -fLO https://persistent.oaistatic.com/codex-app-prod/linux/install-arch.sh
sudo bash install-arch.sh
```

## If something goes wrong

- **`error: you cannot perform this operation unless you are root`**: put `sudo` in front of the command.
- **`error: failed retrieving file ... 404`**: your package list is out of date. Run `sudo pacman -Syu` and try again.
- **`unable to lock database`**: another pacman is still running, maybe in another Terminal window. Wait for it to finish. If you're sure that none is running, quit Local Desktop and open it again: it cleans up after an interrupted install.
- **No space left**: [free up space](#free-up-space), and remove apps you don't use. Never use **Clear storage** in Android's App info: it deletes your whole Linux system.

For anything else, see [Troubleshooting](/docs/user/troubleshooting).
