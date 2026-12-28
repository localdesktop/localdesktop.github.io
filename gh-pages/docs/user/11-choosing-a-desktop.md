---
title: Choosing a desktop
description: Compare Local Desktop's own desktop with KDE Plasma, GNOME, MATE, LXQt, Xfce and elementary OS, and switch between them.
---

| Desktop | Good for | Download | Memory |
|---|---|---|---|
| **Local Desktop** | Touch, on phones and tablets | 244 MB | 115 MB |
| [**KDE Plasma**](#kde-plasma) | Tuning every detail | 393 MB | 973 MB |
| [**GNOME**](#gnome) | A calm screen | 317 MB | 1,085 MB |
| [**MATE**](#mate) | Fans of GNOME 2 | 132 MB | 534 MB |
| [**LXQt**](#lxqt) | Older phones | 89 MB | 391 MB |
| [**Xfce**](#xfce) | A small setup | 19 MB | 541 MB |

Memory: right after the start, without apps, on a tablet emulator. The middle of at least three starts.

The others start with 21 to 30 processes, ours with 11. Turn off [Android's limit of 32](/docs/user/getting-started#read-this-if-you-use-android-12-or-newer) before you use one.

## Switch to another one

1. Open the [settings in Android](/docs/user/changing-settings#settings-in-android).
2. Choose one under **Desktop**.
3. Tap **Restart Local Desktop**. This closes all Linux apps, so save your work first.

![Restart Local Desktop, at the end of the page](/img/settings-restart.webp#boxed)

The first time, it downloads what is missing. Your files and apps are the same in all of them. If a desktop ends in its first minute, Local Desktop's own comes back.

## What is different in the others

- **Touch:** they are made for a mouse. The [touch gestures](/docs/user/using-the-desktop#touch-gestures) work.
- **The [trackpad](/docs/user/using-the-desktop#touch-gestures)** can only be turned on and off in Local Desktop's own desktop.
- **Android's keyboard** only opens with the round button at the side of the screen. You can drag it away.
- **Log out** starts the desktop again. GNOME can't log out: use **Restart Local Desktop**.
- **Wi-Fi, Bluetooth, brightness and power:** only Android's buttons work.

## KDE Plasma

![KDE Plasma with Konsole](/img/desktop-plasma.webp)

## GNOME

![GNOME with its terminal](/img/desktop-gnome.webp)

## MATE

![MATE with its menu](/img/desktop-mate.webp)

## LXQt

![LXQt with its menu](/img/desktop-lxqt.webp)

## Xfce

![Xfce with its menu](/img/desktop-xfce.webp)

## elementary OS

![elementary OS on an Android tablet](/img/blog/elementary-mobile-desktop.webp#boxed)

**Local Desktop: Pantheon** is an app of its own, with elementary OS 8 in its APK of about 210 MB. It needs no internet, not even for the first start, and can be installed next to Local Desktop. [How we made it](/blog/2026/10/16/elementary-mobile) is on the blog.

**Get it:** from its [releases](https://github.com/localdesktop/elementary-mobile/releases). To test it on Google Play, leave your email address in [this discussion](https://github.com/localdesktop/localdesktop.github.io/discussions/354).

What doesn't work:

- **Calculator, Music, Videos, Photos and AppCenter:** they only exist as Flatpaks.
- **Apps you add with `apt`** are gone after an update, which replaces the whole system. Your home folder stays.
- **The GPU:** the CPU draws everything.
- **Sound** isn't reliable.
- **Languages** other than English.

It is a community project, not made or endorsed by [elementary, Inc.](https://elementary.io)
