---
title: Installing apps
description: Install, update and remove Linux apps in the settings, with pacman and from the AUR, choose the app that opens a file, and free up space.
---

## The Apps page

In **Settings** > **Apps**.

<!-- picture: apps-page.webp, the page on a tablet while an app installs, as #boxed -->

- **Search** finds more: every app with a window from Arch Linux ARM.
- **You can close Local Desktop** while it installs. The next start goes on.
- **Remove**, in the menu next to **Open**, takes what only this app used with it. Your files stay.
- **Updates** don't install by themselves, and no notification tells you. Every week or two is enough.
- **RS Code** isn't updated here. Remove it and install it again.

## With pacman

For everything else, such as programs without a window:

| To | In the Terminal |
|---|---|
| Find a program | `pacman -Ss image` |
| Install it | `sudo pacman -Syu imagemagick` |
| Remove it | `sudo pacman -Rns imagemagick` |
| Update everything | `sudo pacman -Syu` |

- **`sudo`** asks for [your phone's lock or your password](/docs/user/changing-settings#account).
- **Always `-Syu`, never `-S`.** With an old list of packages, `-S` fails with `404`, or installs an app that doesn't fit the rest of the system.
- **The apps that came with Local Desktop** can go too. They don't come back.
- **All packages** are on [archlinuxarm.org](https://archlinuxarm.org/packages). Choose **aarch64**.

## The AUR

Here is what pacman doesn't have, such as Google Chrome. Anyone can add a package, so read its page on [aur.archlinux.org](https://aur.archlinux.org) first. **Architecture** must be `aarch64` or `any`.

Install **paru** on [the Apps page](#the-apps-page), then:

```bash
paru -S google-chrome
```

`paru` alone updates everything, the apps of pacman too. Never put `sudo` in front of it.

**Flatpak and Snap** don't work: Android blocks what they are built on. An **AppImage** for ARM does, with **Run** in its menu in **Files**.

## Choose the app that opens a file

- **Once:** **Open with**, in the menu of the file.
- **Always:** check **Always for this type** there.

## Free up space

pacman keeps every package you download in the Terminal. This deletes them, after two questions:

```bash
sudo pacman -Scc
```

The 15 biggest packages:

```bash
pacman -Qi | awk '/^Name/{n=$3} /^Installed Size/{print $4$5, n}' | sort -h | tail -15
```

## If something goes wrong

- **`you cannot perform this operation unless you are root`:** put `sudo` in front.
- **`failed retrieving file ... 404`:** use `-Syu`.
- **`unable to lock database`:** another pacman is running, maybe that of the Apps page. If there is none, **Quit** Local Desktop and open it again.
- **No space left:** [free up space](#free-up-space).
