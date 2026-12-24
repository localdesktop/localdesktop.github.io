---
title: Visual Studio Code
description: Install Visual Studio Code in Local Desktop from the AUR, and how Local Desktop handles the Chromium sandbox for Electron apps.
---

![Visual Studio Code on Local Desktop](/img/vscode.webp)

The real Visual Studio Code runs on Local Desktop, with extensions, the integrated terminal and Git. Together with a physical keyboard, it turns a phone or a tablet into a small development machine.

## Install

VS Code is in the [AUR](/docs/user/installing-apps#the-aur). [Set up paru](/docs/user/installing-apps#set-up-paru) first, then:

```bash
paru -S visual-studio-code-bin
```

Use the `-bin` package. It installs Microsoft's ready-made ARM64 build, instead of building VS Code from source, which takes hours on a phone and may run out of memory. It still takes a while, because your phone packs and unpacks it. You need about 2.5 GB of free storage while it installs, and 1 GB afterwards.

VS Code is then in **Applications**. From the Terminal, `code .` opens the current folder. The first time, it asks you to sign in to GitHub Copilot: choose **Continue without Signing In** if you don't want that.

## Compatibility note

VS Code is built on Electron, which is built on Chromium. Chromium protects itself with a sandbox that needs Linux user namespaces, and Android doesn't let apps use those. So VS Code, and every other app built on Electron, has to run without it.

Local Desktop takes care of that, from **Applications** and in the Terminal, so there's nothing for you to do. For what it means, see [Chromium](/docs/user/app-compatibility/chromium#compatibility-note).

## Tips

- Your Linux home folder is the best place for projects. Git and `npm install` are a lot slower in your [Android storage](/docs/user/sharing-files-with-android).
- VS Code is heavy. On phones with 8 GB of RAM or less, close other big apps, like Firefox with many tabs.
- [RS Code](/docs/user/app-compatibility/vs-code-in-rust) looks and works like VS Code, but isn't built on Electron.
