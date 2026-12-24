---
title: Chromium
description: Install Chromium in Local Desktop, and why it shows a --no-sandbox warning.
---

Chromium is the open-source browser that Google Chrome is built on. It's a good second browser next to Firefox, for sites that only test with Chrome, or for Chrome's developer tools. Google Chrome itself is not in pacman, but it is in the [AUR](/docs/user/installing-apps#the-aur): `paru -S google-chrome` installs Google's own ARM64 build.

![Chromium on Local Desktop, showing the --no-sandbox warning](/img/chromium.webp#boxed)

## Install

```bash
sudo pacman -Syu chromium
```

It's about 470 MB once installed. Open it from **Applications**.

## Compatibility note

When Chromium opens, a bar says:

> You are using an unsupported command-line flag: --no-sandbox. Stability and security will suffer.

This is expected, and you can close the bar. Why?

Chromium normally runs every website in a **sandbox**, a locked-down process that can't touch the rest of your system, even if the site exploits a bug in the browser. That sandbox is built on Linux user namespaces, and Android doesn't let apps use them. Without the flag, Chromium doesn't start at all.

So Local Desktop adds `--no-sandbox` by itself. Google Chrome and other apps built on Chromium get it too when you open them from **Applications** or **Files**. In the Terminal, add it to Google Chrome yourself: `google-chrome-stable --no-sandbox`.

What it means for you: a website that manages to exploit a Chromium bug is not stopped by the sandbox, so keep Chromium up to date with `sudo pacman -Syu`, and don't use it for sites you don't trust. Firefox in Local Desktop has a similar trade-off, see [Firefox](/docs/user/app-compatibility/firefox#what-this-means-for-security).

## Tips

- **Text too small or too big?** Chromium follows the **Size** in Local Desktop's Settings. You can also zoom each site with `Ctrl` `+` and `Ctrl` `-`, or set a default in **Settings** > **Appearance** > **Page zoom**.
- **WebGL**: without [GPU acceleration](/docs/user/using-the-gpu), Chromium turns WebGL off, so some 3D sites and map views use a slower mode or don't load.
- **Sign in to sync?** Chromium no longer supports signing in to a Google account to sync bookmarks and passwords. Use the export and import in **Bookmarks** > **Bookmark manager**, or a password manager's extension.
