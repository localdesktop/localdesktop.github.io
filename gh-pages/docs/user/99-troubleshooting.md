---
title: Troubleshooting
description: Fixes for a stuck setup, a black screen, sudden shutdowns, a forgotten password, missing internet or sound, and apps that don't start.
---

## Something hangs or looks wrong

![Force quit](/img/tools-force-quit.webp#boxed)

- **One app:** **Force quit**, in the menu of the bear. It also shows how much memory and processor each app uses. What you didn't save is lost.
- **Everything:** **Restart desktop**, in the same menu. If nothing reacts, tap **Restart Local Desktop** in the [settings in Android](/docs/user/changing-settings#settings-in-android). Both close all Linux apps.

![An app isn't responding](/img/app-not-responding.webp#boxed)

## This device can't run Linux

![The check before the install failed](/img/setup-unsupported.webp#boxed)

The check before the install failed. Usually one of these is in the way:

- **An SD card:** move the app to the internal storage.
- **Root or a custom ROM:** turn off modules that change how apps run.
- **A chip that isn't arm64**, as in most emulators on a PC.

If [Termux](https://termux.dev) with `proot-distro` works on this phone, please [tell us](https://github.com/localdesktop/localdesktop.github.io/issues).

## Setup stopped

![Try again, at the bottom](/img/setup-stopped.webp#boxed)

The reason is next to it, and in red under **Log**. Then **Try again**: it continues where it stopped.

- **Check the internet connection.**
- **No space left:** setup needs [5 GB](/docs/user/getting-started#what-you-need).

## The screen stays black

Wait 30 seconds. Then open the [settings in Android](/docs/user/changing-settings#settings-in-android), choose **Local Desktop** under **Desktop** and tap **Restart Local Desktop**. If it stays black, the reason is in [the logs](/docs/developer/reading-the-logs).

## Local Desktop closes by itself

1. On Android 12 and newer, turn off [Android's process limit](/docs/user/getting-started#read-this-if-you-use-android-12-or-newer).
2. Let it run in the background. Each brand has its own names for this.

   ![App battery usage](/img/battery-step-1.webp#step) ![Allow background usage](/img/battery-step-2.webp#step) ![Unrestricted](/img/battery-step-3.webp#step)

3. Close big apps. Android ends apps when the memory is full.

## I forgot my password

Choose another one in the [settings](/docs/user/changing-settings#account). They don't ask for the old one.

## No internet in Linux apps

Or a name in your VPN isn't found: Linux uses Android's name servers, unless you wrote an `/etc/resolv.conf` of your own. Delete it, then **Restart desktop**:

```bash
sudo rm /etc/resolv.conf
```

## An app doesn't start

![Two notifications about Firefox](/img/app-stopped.webp#boxed)

1. Give big apps half a minute the first time.
2. Update everything: **Settings** > **Apps**, or `sudo pacman -Syu`.
3. Tap **Details** in the notification that it stopped. The last lines say why. Without one, start it in the **Terminal**, such as `gimp`.
4. Try it [without the GPU](/docs/user/using-the-hardware#gpu).

### The window terminated unexpectedly

VS Code and other apps built on Chromium show a reason and a code:

| Reason and code | What happened |
|---|---|
| `killed`, 9 | Android ended it. Turn off [Android's process limit](/docs/user/getting-started#read-this-if-you-use-android-12-or-newer), or close big apps |
| `crashed`, 31 | The app's sandbox and Android's didn't get along. Update Local Desktop, and if it stays, [tell us](https://github.com/localdesktop/localdesktop.github.io/issues) |
| `crashed`, 5, 6 or 11 | A bug in the app or its driver. Try it [without the GPU](/docs/user/using-the-hardware#gpu) |

Some apps [can't work here](/docs/user/choosing-apps#what-doesnt-work). If it doesn't even install, see [Installing apps](/docs/user/installing-apps#if-something-goes-wrong).

## An app is too small, too large or blurry

Change **Size** in [Settings](/docs/user/changing-settings). A few very old apps, such as `xterm`, ignore it.

## No sound

- **Volume:** tap the symbols next to the clock.
- **Another Android app is in front:** sound [pauses](/docs/user/using-the-desktop#background-and-quit).
- **Only one app is silent:** it may [need PipeWire or JACK](/docs/user/using-the-hardware#what-doesnt-work).

## The storage is full

![What Linux uses, in About](/img/settings-about.webp#boxed)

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
