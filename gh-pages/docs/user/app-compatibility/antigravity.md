---
title: Google Antigravity
description: Install Google Antigravity in Local Desktop, as a command line tool and as a desktop app. Which build to pick, how to sign in, and how to keep it up to date.
---

![The Antigravity desktop app on Local Desktop](/img/antigravity.webp)

[Google Antigravity](https://antigravity.google) lets AI agents plan and write code for you. Google makes it for ARM Linux too, so both the command line tool and the desktop app run on Local Desktop. Start with the command line tool: it's one download, and needs less memory.

## Install the CLI

In the Terminal:

```bash
curl -fsSL https://antigravity.google/cli/install.sh | bash
```

Close the Terminal and open a new one, so that it finds the new command. Then go to your project and start it:

```bash
cd ~/my-project
agy
```

## Install the desktop app

The desktop app is in the [AUR](/docs/user/installing-apps#the-aur). [Set up yay](/docs/user/installing-apps#set-up-yay) first, then:

```bash
yay -S antigravity
```

This downloads Google's own ARM64 build, about 220 MB, and puts it in **Applications**. You need about 2 GB of free storage while it installs, and 1 GB afterwards.

Don't use the `.deb` file from Google's website, which is for Debian and Ubuntu, or the `.AppImage`, which needs a kernel feature (FUSE) that Android doesn't give to apps.

## Sign in

Choose **Continue with Google**. Firefox opens with Google's sign-in page.

## Update

- The CLI updates itself.
- The desktop app comes with `yay -Syu`, like your other apps. It can be a few days behind Google's website.

## Compatibility note

- The desktop app is built on Electron. Local Desktop starts it without the Chromium sandbox, see [Visual Studio Code](/docs/user/app-compatibility/visual-studio-code#compatibility-note).
- The CLI's `--sandbox` option has no effect here, because Android doesn't give apps the kernel feature it needs (Landlock). An agent can read and change everything in your home folder, so read what it asks before you allow it.
- If `agy` ends right after it starts, update Local Desktop. Versions up to 4.0.1 could crash programs written in Go.

## Tips

- The desktop app needs about 1 GB of memory before you open a project. On a phone with 8 GB or less, use the CLI.
- Keep your projects in your Linux home folder. Git is a lot slower in your [Android storage](/docs/user/sharing-files-with-android).
