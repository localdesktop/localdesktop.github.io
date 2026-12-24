---
title: RS Code
description: Install RS Code, Visual Studio Code rebuilt in Rust, in Local Desktop. Which package to download, what works, and how it differs from VS Code.
---

![RS Code on Local Desktop, with the Local Desktop repository open](/img/rs-code.webp)

[RS Code](https://rscode.app) is an open-source rebuild of Visual Studio Code in Rust. It looks and works like VS Code, with the same shortcuts, settings and extensions, but without Electron and its built-in browser. The editor, the integrated terminal, Git, extensions and the Markdown preview all work on Local Desktop.

## Install

Setup can install RS Code for you. To install it later:

1. In Firefox, open the [latest release](https://github.com/rokartur/rscode/releases/latest) and download the file that ends in `linux-arm64.pacman`. It's about 140 MB.
2. In the Terminal, update the system and install the file:

   ```bash
   sudo pacman -Syu git
   sudo pacman -U ~/Downloads/RSCode-*-linux-arm64.pacman
   ```

RS Code is now in **Applications**. Git is only there for the Source Control view.

There is also an `rscode` package in the [AUR](/docs/user/installing-apps#the-aur), but it builds RS Code from source. That takes hours on a phone and may run out of memory.

## Update

RS Code doesn't update itself on Linux, and `pacman -Syu` doesn't know about it. Delete the old file from `Downloads`, then download and install the new one the same way. Your settings and extensions stay.

## Compatibility note

RS Code needs no workarounds. Unlike [VS Code](/docs/user/app-compatibility/visual-studio-code) and other Electron apps, it has no Chromium sandbox.

Extensions come from [Open VSX](https://open-vsx.org), not from Microsoft's marketplace. Most popular ones are there, but some of Microsoft's own are not, such as Pylance.

## Tips

- RS Code opens a new folder in Restricted Mode, like VS Code does. Choose **Manage** > **Trust** to use tasks, debugging and all extensions.
- Expect about 600 MB of memory for a small project. A Markdown preview needs about as much again.
- Keep your projects in your Linux home folder. Git is a lot slower in your [Android storage](/docs/user/sharing-files-with-android).
