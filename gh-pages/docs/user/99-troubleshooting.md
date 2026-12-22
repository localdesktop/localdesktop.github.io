---
title: Troubleshooting
description: Fixes for the most common Local Desktop problems, from "Device Unsupported" and a stuck installer to a black screen, sudden shutdowns and missing sound.
---

Most problems in Local Desktop come from a handful of causes. Find what you see below. If it's not here, see [Report a bug](#report-a-bug) at the end.

## "This device can't run Linux"

When it starts, Local Desktop first checks that it can run Linux with PRoot on your device. If that test fails, you see **This device can't run Linux** instead of the setup screen.

This is rare on a normal phone. It usually means something special about the device:

- **The app is on an SD card**, or on another unusual file system. Move Local Desktop back to the internal storage in **App info** > **Storage**.
- **The phone is rooted, or runs a custom ROM** with extra security changes (some Magisk modules, SELinux tweaks or kernels block what PRoot needs). Try turning those off.
- **The phone isn't arm64.** Local Desktop only runs on 64-bit ARM devices. Very old phones, a few cheap tablets and most Android emulators on a PC (x86_64) are not supported.

If [Termux](https://termux.dev/) with `proot-distro` works on the same phone, please [open an issue](https://github.com/localdesktop/localdesktop.github.io/issues) with your phone model and Android version. That means Local Desktop should work too, and we want to fix it.

## The setup is stuck or fails

The first run downloads Arch Linux (about 150 MB) and then installs the desktop with `pacman` (a few hundred MB more), so it needs a working internet connection the whole time.

- **The percentage doesn't move for a long time.** Look at the line under the step name: while it downloads, it shows how many MB are done and how fast. Tap **Log** to see what `pacman` is doing right now, and **Manual** to go back. If the last lines are still changing, it's just slow. Keep the app open in front, with the screen on.
- **"Setup stopped".** Something failed, usually the connection. Local Desktop already tried a few times by itself. The reason is on the screen and in red in the log. Check your connection (and turn off a VPN or private DNS that blocks downloads), then tap **Try again**. What was already downloaded is kept, so it picks up where it stopped.
- **The download is broken.** If unpacking Arch Linux fails, Local Desktop deletes the file, and **Try again** downloads it from the start.

## Black screen

If you see a black screen after the setup, or after you changed a setting:

1. Wait 30 seconds. The very first start of the desktop takes longer than the next ones.
2. Open [Local Desktop settings](/docs/user/changing-settings) from **App info**, tap **Restore defaults**, then **Restart Local Desktop**. This undoes any change to the commands or the user.
3. If you [use another user](/docs/user/creating-a-normal-user), make sure it exists. Set **User** back to `root` to check.
4. Still black? The reason is in the logs. See [Reading the logs](/docs/developer/reading-the-logs).

## Local Desktop closes by itself

On Android 12 and newer, this is almost always the **phantom process killer**, which stops apps that start many processes. A Linux desktop does exactly that. Turn it off as described in [Read this if you use Android 12 or newer](/docs/user/getting-started#read-this-if-you-use-android-12-or-newer).

Other things that help:

- Turn off battery optimization for Local Desktop: **App info** > **App battery usage** > **Allow background usage** > **Unrestricted**. The names are a bit different on each brand, and some brands, like Xiaomi, Oppo, OnePlus and Huawei, are very aggressive at closing apps in the background.

  ![App battery usage in App info](/img/battery-step-1.webp#step) ![Allow background usage](/img/battery-step-2.webp#step) ![Choose Unrestricted](/img/battery-step-3.webp#step)

- Close heavy apps you don't use. Firefox with many tabs uses a lot of memory, and Android closes apps when memory runs out.

## Installing an app fails

Most pacman errors come from an out-of-date package list or a full disk. Always install with `pacman -Syu <app>`, not `-S`. [Installing apps](/docs/user/installing-apps#if-something-goes-wrong) explains the common error messages.

If the error says `could not satisfy dependencies` and mentions `pipewire` or `wireplumber`, update Local Desktop and open it once. Older versions held PipeWire back, which breaks `pacman -Syu` once Arch moves on.

## "whoami: cannot find name for user ID"

Your [normal user](/docs/user/creating-a-normal-user) can't read `/etc/passwd`, so programs can't find its name, and `pacman`, `makepkg` and `yay` fail too. Older versions of Local Desktop left those files unreadable after some updates. Update Local Desktop and open it once, or fix it yourself as root:

```bash
chmod 644 /etc/passwd /etc/group
```

## No sound

- Local Desktop installs the sound server (`pulseaudio`) in the background the first time the desktop starts, which needs the internet. Connect, then leave the app and come back. If that doesn't help, run `pacman -Syu` and restart the app.
- Apps that only speak PipeWire or JACK, such as EasyEffects, have no sound server to talk to.
- Sound pauses when you switch to another app (unless you use an [external display](/docs/user/using-an-external-display)). Come back to Local Desktop and it plays again.
- Check Android's media volume, and the volume icon on the Xfce panel.
- If you changed the **Launch** command, make sure it still exports `PULSE_SERVER`. See [Changing the desktop environment](/docs/user/changing-the-desktop-environment#launch).

## The keyboard doesn't come up

- In apps that run through Xwayland (mostly older apps), the Android keyboard doesn't open by itself. Open **Applications** > **Accessories** > **On-screen keyboard** instead.
- `Alt+Tab` or the `Meta` key on a physical keyboard do something in Android instead of the desktop? See [Using a physical keyboard](/docs/user/using-a-physical-keyboard).

## Text is too small or too big

Local Desktop sets the scale from your screen's density, and resets it when the screen changes size. To make text a bit bigger without changing the whole scale, open **Applications** > **Settings** > **Appearance** > **Fonts** and pick a bigger size for the **Default Font**.

## Running out of storage

Linux, its apps and their caches all count as Local Desktop's app data in Android. To free some space:

```bash
pacman -Scc
```

This clears pacman's cache of downloaded packages, which can be several GB after a few updates. Also look for big folders with `du -sh ~/* ~/.cache/*`.

:::danger
Never use **Clear storage** in Local Desktop's App info, and never uninstall the app, unless you want to start from scratch. Both delete Arch Linux and everything in it, including your Linux home folder. Files in your [Android storage](/docs/user/sharing-files-with-android) are safe.
:::

## Report a bug

If nothing here helped, please [open an issue on GitHub](https://github.com/localdesktop/localdesktop.github.io/issues) and include:

- Your phone model and Android version.
- The Local Desktop version (in **App info**, at the bottom).
- What you did, what you expected, and what happened instead. A screenshot or a screen recording helps a lot.
- The logs, if you can. [Reading the logs](/docs/developer/reading-the-logs) explains how to get them, even without a computer.
