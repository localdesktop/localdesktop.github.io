---
title: Getting started
description: Install Local Desktop, get through the first run, and learn the few things every new user should know.
---

Welcome to Local Desktop!

## What you need

- An Android phone or tablet with a 64-bit ARM chip (arm64). This is almost every Android device made in the last few years. Android 7 or newer works, but Android 11 or newer gives you the best experience.
- About 5 GB of free storage for Linux and the desktop, plus whatever you install later.
- An internet connection for the first run. After that, the desktop works offline, unless you want to install more apps.

No root is needed. Local Desktop runs Linux with [PRoot](https://proot-me.github.io/), inside the app's own storage, so it can't touch your Android system.

## Install the app

Download the latest APK from the [GitHub Releases page](https://github.com/localdesktop/localdesktop.github.io/releases) and open it. Android asks you to allow installing apps from your browser or file manager the first time, which is normal for any app outside of Google Play.

## The first start

Open Local Desktop. It starts to download Arch Linux right away, and meanwhile asks you three things:

1. **Choose your desktop.** Take **Local Desktop** if you are not sure: it's made for phones and tablets, and this manual describes it. The others, from **KDE Plasma** and **GNOME** to **Xfce**, are made for PCs. [Compare them](/docs/user/choosing-a-desktop), or switch later.
2. **Create your account.** Choose a **Username** (small letters, digits, `_` and `-`, with a letter first) and a **Password**. You need the password to install apps.
3. **Add apps.** Pick any of **paru** (for the [AUR](/docs/user/installing-apps#the-aur)), **RS Code**, **Claude Desktop**, **Codex**, **Antigravity** and **OpenCode**, or none. paru is ticked already. They install after the desktop has opened, so you don't wait for them. A notification tells you when each one is ready.

![Choose your desktop, with the download running at the bottom](/img/setup-desktop.webp#boxed)

After that you see this manual, with the progress along the bottom. Setup takes 10 to 30 minutes, depending on your phone and your connection. The desktop then opens by itself, and from then on it starts in a few seconds.

Keep the app open until setup is done. If it gets closed, open it again and it continues where it stopped.

:::tip Already a Termux user?
Local Desktop doesn't need Termux, proot-distro, Termux:X11 or a VNC viewer. Everything (Linux, the display server and the audio) is inside this one app.
:::

## What you get

![The desktop, with the menu bar at the top, two windows and the dock at the bottom](/img/desktop.webp)

- **Files**, **Terminal** and **Settings**, made for this desktop.
- **Firefox**, a real desktop browser, developer tools included.
- **Kate** for text, **Okular** for PDFs and other documents, **Gwenview** for pictures, **Ark** for archives such as ZIP files, and **KCalc**, a calculator.
- **Sound**, with no setup.
- **GPU acceleration** on most Snapdragon phones. See [Using the GPU](/docs/user/using-the-gpu).
- **This manual** as a PDF, in your **Documents** folder.

The [other desktops](/docs/user/choosing-a-desktop) come with their own file manager, terminal and text editor, and Firefox.

## Install more apps

Open the **Terminal** and type one command. For GIMP, for example:

```bash
sudo pacman -Syu gimp
```

[Installing apps](/docs/user/installing-apps) explains the rest: how to find, open, update and remove apps.

## Updating from an older version

Older versions had only Xfce. When you update, your Linux system, your apps and your files stay, and Local Desktop installs what the new desktop needs. The rest depends on whether you ever made a Linux user:

- **No:** Local Desktop asks for a desktop and an account. Everything in root's home folder then moves to your new one.
- **Yes**, even if only for `yay`: nothing is asked, and the new desktop starts as that user. If your old desktop ran as `root`, its files stay in `/root`. To copy your documents, for example:

  ```bash
  sudo cp -r /root/Documents ~/
  sudo chown -R $USER: ~/Documents
  ```

Want Xfce back? [Choose it in the settings](/docs/user/choosing-a-desktop#switch-to-another-one). Your own start commands no longer work.

## Read this if you use Android 12 or newer

:::warning Important
If Local Desktop sometimes closes by itself, this is probably why.
:::

Android 12 added the "phantom process killer". It stops apps that start more than 32 child processes, or that use a lot of CPU in the background. A Linux desktop easily starts more than 32 processes, so without this change Android may **suddenly shut down** Local Desktop (and Termux has the same problem).

### On Samsung, Pixel and most other phones with Android 14 or newer

1. Turn on **Developer options**: go to **Settings** > **About phone** and tap **Build number** 7 times.
2. In **Settings** > **Developer options**, find **Disable child process restrictions** and turn it on.

![Tap Build number 7 times in About phone](/img/developer-options-step-1.webp#step) ![Turn on Disable child process restrictions in Developer options](/img/developer-options-step-2.webp#step)

### On other phones

If your phone doesn't have that switch, you can turn the limit off with [adb](https://developer.android.com/tools/adb) from a computer (or from another phone with wireless debugging):

```bash
adb shell "/system/bin/device_config set_sync_disabled_for_tests persistent"
adb shell "/system/bin/device_config put activity_manager max_phantom_processes 2147483647"
adb shell settings put global settings_enable_monitor_phantom_procs false
```

These settings stay after a reboot. You only need to do this once.

## Where to go next

- [Using the desktop](/docs/user/using-the-desktop): the dock, windows, touch gestures and the keyboard.
- [Installing apps](/docs/user/installing-apps): pacman, the AUR, and why some apps are missing.
- [Changing settings](/docs/user/changing-settings): dark mode, sizes and your password.
- [Choosing a desktop](/docs/user/choosing-a-desktop): KDE Plasma, GNOME and others.
- [Sharing files with Android](/docs/user/sharing-files-with-android): your photos, downloads and documents, inside Linux.
- [App guides](/docs/user/app-compatibility/firefox): tips for Firefox, Chromium, LibreOffice, GIMP and more.
- [Troubleshooting](/docs/user/troubleshooting): if something doesn't work.

## What didn't work?

We are still working hard on the app. If you find a bug, please open an issue on [GitHub](https://github.com/localdesktop/localdesktop.github.io/issues) with your phone model and Android version. And if you like Local Desktop, please star the project to show your support, it keeps us motivated 🙏
