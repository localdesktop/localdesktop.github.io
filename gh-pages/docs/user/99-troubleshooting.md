---
title: Troubleshooting
description: Fixes for a stuck setup, a black screen, sudden shutdowns, a forgotten password, missing internet or sound, and apps that don't start.
---

## Something hangs or looks wrong

**Restart desktop**, in the menu of the bear. If the desktop doesn't react, tap **Restart Local Desktop** in the [settings in Android](/docs/user/changing-settings#settings-in-android). Both close all Linux apps.

## This device can't run Linux

The check before the install failed. Usually one of these is in the way:

- **An SD card:** move the app to the internal storage.
- **Root or a custom ROM:** turn off modules that change how apps run.
- **A chip that isn't arm64**, as in most emulators on a PC.

If [Termux](https://termux.dev) with `proot-distro` works on this phone, please [tell us](https://github.com/localdesktop/localdesktop.github.io/issues).

## Setup stopped

The reason is next to it, and in red under **Log**. Then **Try again**: it continues where it stopped.

- **Check the internet connection:** a VPN or a private DNS may block the download.
- **No space left:** setup needs [5 GB](/docs/user/getting-started#what-you-need).

## The screen stays black

Wait 30 seconds. Then open the [settings in Android](/docs/user/changing-settings#settings-in-android), choose **Local Desktop** under **Desktop** and tap **Restart Local Desktop**. If it stays black, the reason is in [the logs](/docs/developer/reading-the-logs).

## Local Desktop closes by itself

1. On Android 12 and newer, turn off [Android's process limit](/docs/user/getting-started#read-this-if-you-use-android-12-or-newer).
2. Let it run in the background. Each brand has its own names for this.

   ![App battery usage](/img/battery-step-1.webp#step) ![Allow background usage](/img/battery-step-2.webp#step) ![Unrestricted](/img/battery-step-3.webp#step)

3. Close big apps. Android ends apps when the memory is full.

## I forgot my password

Choose another one in **Settings** > **Account**. It doesn't ask for the old one.

## No internet in Linux apps

Linux asks the name server in `/etc/resolv.conf`, which some VPNs and Wi-Fi networks block. Try mobile data, or another name server:

```bash
echo 'nameserver 8.8.8.8' | sudo tee /etc/resolv.conf
```

## An app doesn't start

1. Give big apps half a minute the first time.
2. Update everything: `sudo pacman -Syu`.
3. Start it in the **Terminal**, such as `gimp`. The last lines say why it stops.
4. Try it [without the GPU](/docs/user/using-the-hardware#gpu).

Some apps [can't work here](/docs/user/choosing-apps#what-doesnt-work). If it doesn't even install, see [Installing apps](/docs/user/installing-apps#if-something-goes-wrong).

## An app is too small, too large or blurry

Change **Size** in [Settings](/docs/user/changing-settings). A few very old apps, such as `xterm`, ignore it.

## No sound

- **Volume:** tap the clock.
- **Another Android app is in front:** sound [pauses](/docs/user/using-the-desktop#background-and-quit).
- **Only one app is silent:** it may [need PipeWire or JACK](/docs/user/using-the-hardware#what-doesnt-work).

## The storage is full

**Settings** > **About** shows what Linux uses. [Delete old packages](/docs/user/installing-apps#free-up-space), then look for big folders:

```bash
du -sh ~/* ~/.cache/* | sort -h
```

:::danger

Never uninstall the app or use **Clear storage** in Android. Both delete Linux and your home folder.

:::

## Updating from an older version

Linux, your apps and your files stay. Older versions ran the desktop as `root`:

- **You are asked for an account:** the files of `root` move to your home folder.
- **You already made a user:** the desktop starts as this one. The files of `root` stay in `/root`. To copy your documents:

  ```bash
  sudo cp -r /root/Documents ~/
  sudo chown -R $USER: ~/Documents
  ```

## Report a bug

[Open an issue](https://github.com/localdesktop/localdesktop.github.io/issues) with what is in **Settings** > **About**, what you did, and what happened. A screenshot and [the logs](/docs/developer/reading-the-logs) help a lot.
