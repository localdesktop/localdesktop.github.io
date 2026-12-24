---
title: Installing apps
description: Install, update and remove Linux apps with pacman and the AUR, choose the app that opens a file, and free up space.
---

<!-- part: applist -->

## With pacman

![GIMP in Applications](/img/applications.webp#boxed)

| To | In the Terminal |
|---|---|
| Find an app | `pacman -Ss office` |
| Install it | `sudo pacman -Syu gimp` |
| Remove it | `sudo pacman -Rns gimp` |
| Update everything | `sudo pacman -Syu` |

- **Your password** doesn't show while you type it.
- **Always `-Syu`, never `-S`.** With an old list of packages, `-S` fails with `404`, or installs an app that doesn't fit the rest of the system.
- **Linux doesn't update by itself.** Every week or two is enough.
- **The apps that came with Local Desktop** can go too. They don't come back.
- **All packages** are on [archlinuxarm.org](https://archlinuxarm.org/packages). Choose **aarch64**.

## The AUR

Here is what pacman doesn't have, such as Google Chrome. Anyone can add a package, so read its page on [aur.archlinux.org](https://aur.archlinux.org) first. **Architecture** must be `aarch64` or `any`.

```bash
paru -S google-chrome
```

`paru` alone updates everything, the apps of pacman too. Never put `sudo` in front of it.

If you didn't choose paru during setup:

```bash
sudo pacman -Syu --needed git base-devel
git clone https://aur.archlinux.org/paru-bin.git
cd paru-bin && makepkg -si
```

**Flatpak and Snap** don't work: Android blocks what they are built on. An **AppImage** for ARM does, with **Run** in its menu in **Files**.

## Choose the app that opens a file

- **Once:** **Open with**, in the menu of the file.
- **Always:** in the Terminal. The names of the apps are in `/usr/share/applications`.

  ```bash
  xdg-mime default gimp.desktop image/png
  ```

## Free up space

pacman keeps every package it downloads. This deletes them, after two questions:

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
- **`unable to lock database`:** another pacman is running. If there is none, **Quit** Local Desktop and open it again.
- **No space left:** [free up space](#free-up-space).
