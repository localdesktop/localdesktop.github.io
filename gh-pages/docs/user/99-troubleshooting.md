---
title: Troubleshooting
description: Fixes for the most common Local Desktop problems, from a stuck setup and apps that don't start to a forgotten password, sudden shutdowns and missing sound.
---

Find what you see below. If it's not here, see [Report a bug](#report-a-bug) at the end.

## Restart the desktop

This is the first thing to try when something hangs or looks wrong. It closes all your Linux apps, so save your work if you can.

- Tap the bear at the top left, then **Restart desktop**.
- The desktop doesn't react? Open the [settings in Android](/docs/user/changing-settings#settings-in-android) and tap **Restart Local Desktop**.

## "This device can't run Linux"

When it starts, Local Desktop first checks that it can run Linux on your device. If you see this message, there is usually something special about the device:

- **The app is on an SD card**, or on another unusual file system. Move Local Desktop back to the internal storage in **App info** > **Storage**.
- **The phone is rooted, or runs a custom ROM** with extra security changes. Some Magisk modules, SELinux tweaks or kernels block what Local Desktop needs. Try turning those off.
- **The phone isn't arm64.** Very old phones, a few cheap tablets and most Android emulators on a PC (x86_64) are not supported.

If [Termux](https://termux.dev/) with `proot-distro` works on the same phone, please [open an issue](https://github.com/localdesktop/localdesktop.github.io/issues) with your phone model and Android version. Then Local Desktop should work too, and we want to fix it.

## The setup is stuck or fails

Setup downloads several hundred MB, so it needs a working internet connection the whole time. Keep the app open in front.

- **Nothing seems to happen.** Tap **Log** at the bottom. If the last lines still change, it's just slow.
- **"Setup stopped".** The reason is next to it, and in red in the log. Usually it's the connection: check it, turn off a VPN or private DNS that blocks downloads, then tap **Try again**. It continues where it stopped.
- **The app was closed.** Open it again. It continues too.
- **No space left.** Free some storage in Android, then tap **Try again**.

## Black screen

Wait 30 seconds first, the very first start takes longer. Then [restart the desktop](#restart-the-desktop). If you use another desktop, choose **Local Desktop** in the [settings in Android](/docs/user/changing-settings#settings-in-android) and restart again.

Still black? The reason is in [the logs](/docs/developer/reading-the-logs).

## Local Desktop closes by itself

On Android 12 and newer, this is almost always the **phantom process killer**, which stops apps that start many processes. A Linux desktop does exactly that. Turn it off as described in [Read this if you use Android 12 or newer](/docs/user/getting-started#read-this-if-you-use-android-12-or-newer).

Other things that help:

- Turn off battery optimization for Local Desktop: **App info** > **App battery usage** > **Allow background usage** > **Unrestricted**. The names are a bit different on each brand, and some brands, like Xiaomi, Oppo, OnePlus and Huawei, are very aggressive at closing apps in the background.

  ![App battery usage in App info](/img/battery-step-1.webp#step) ![Allow background usage](/img/battery-step-2.webp#step) ![Choose Unrestricted](/img/battery-step-3.webp#step)

- Close heavy apps you don't use. Firefox with many tabs uses a lot of memory, and Android closes apps when memory runs out.

## I forgot my password

Choose a new one in **Settings** > **Account**. It doesn't ask for the old one.

## No internet in Linux apps

If Chrome on your phone can open a website but Firefox in Local Desktop can't, the network probably blocks the name server that Linux uses (`1.1.1.1`). Some VPNs, and the Wi-Fi of some hotels, schools and companies, do that.

Turn off the VPN, or try mobile data. Or let Linux use another name server, such as Google's:

```bash
echo 'nameserver 8.8.8.8' | sudo tee /etc/resolv.conf
```

## Installing an app fails

Most errors come from an old package list or a full disk. Always install with `sudo pacman -Syu` and the name of the app, not with `-S`. [Installing apps](/docs/user/installing-apps#if-something-goes-wrong) explains the common messages.

## An app doesn't start

1. Give it a moment. Big apps like GIMP and LibreOffice can take half a minute the first time.
2. Start it from the **Terminal**, by its package name for most apps, such as `gimp`. If it stops, the last lines say why.
3. Update everything with `sudo pacman -Syu`. An app that's newer than the rest of the system often doesn't start.
4. Try it [without the GPU](/docs/user/using-the-gpu#turn-it-off).

Some apps can't work here, because they need something that Android doesn't give to apps: Flatpak and Snap apps, Docker, and apps made only for PCs (x86_64).

## An app looks wrong, tiny or blurry

- **Too small or too large?** Change **Size** in **Settings** > **General**. A few very old apps, such as `xterm`, ignore it.
- **Blurry?** Some apps are only sharp when **Size** is 100%, 200% or 300%.
- **Parts of the window are missing or wrong?** Close the app and open it again. If that doesn't help, try it [without the GPU](/docs/user/using-the-gpu#turn-it-off).

## The keyboard doesn't come up

Tap the text field once more. Some older apps don't tell the desktop that you want to type: tap the clock, then **Keyboard**.

`Alt+Tab` or the `Super` key on a physical keyboard do something in Android instead? See [Using a physical keyboard](/docs/user/using-a-physical-keyboard#alttab-and-the-super-key).

## No sound

- Check the volume: tap the clock, or use Android's volume buttons.
- Sound pauses when you switch to another Android app, unless you use an [external display](/docs/user/using-an-external-display). Come back and it plays again.
- [Restart the desktop](#restart-the-desktop).
- Apps that only work with PipeWire or JACK, such as EasyEffects, have no sound.

## Running out of storage

**Settings** > **About** shows how much Linux uses and how much is free. [Free up space](/docs/user/installing-apps#free-up-space) explains how to delete the packages that pacman keeps, which can be several GB.

Also look for big folders in your home folder:

```bash
du -sh ~/* ~/.cache/*
```

:::danger
Never use **Clear storage** in Local Desktop's App info, and never uninstall the app, unless you want to start from scratch. Both delete Linux and everything in it, including your home folder. Files in your [Android storage](/docs/user/sharing-files-with-android) are safe.
:::

## Report a bug

If nothing here helped, please [open an issue on GitHub](https://github.com/localdesktop/localdesktop.github.io/issues) and include:

- Your phone model, your Android version and the version of Local Desktop. All three are in **Settings** > **About**.
- What you did, what you expected, and what happened instead. A screenshot or a screen recording helps a lot.
- The logs, if you can. [Reading the logs](/docs/developer/reading-the-logs) explains how to get them, even without a computer.
