---
title: Choosing a desktop
description: Compare Local Desktop's own desktop with KDE Plasma, GNOME, MATE, LXQt, Xfce and elementary OS, and switch between them.
---

| Desktop | Good for | Download | Memory | Processes |
|---|---|---|---|---|
| **Local Desktop** | Touch, on phones and tablets | 173 MB | 115 MB | 11 |
| [**KDE Plasma**](#kde-plasma) | Changing every detail | 317 MB | 973 MB | 27 |
| [**GNOME**](#gnome) | A calm screen | 245 MB | 1,085 MB | 30 |
| [**MATE**](#mate) | Fans of GNOME 2 | 122 MB | 534 MB | 25 |
| [**LXQt**](#lxqt) | Older phones | 81 MB | 391 MB | 21 |
| [**Xfce**](#xfce) | A small download | 20 MB | 541 MB | 24 |

Memory and processes are from right after the start, without apps, on an Android tablet emulator. We started each desktop at least three times and took the middle value.

Before you use one of the others, turn off [Android's limit of processes](/docs/user/getting-started#read-this-if-you-use-android-12-or-newer).

## Switch to another one

1. Open the [settings in Android](/docs/user/changing-settings#settings-in-android).
2. Choose one under **Desktop**.
3. Tap **Restart Local Desktop**. This closes all Linux apps, so save your work first.

The first time, it downloads what is missing. Your files and apps are the same in all of them. If a desktop ends in its first minute, Local Desktop's own comes back.

## What is different in the others

- **Touch:** they are made for a mouse. The [touch gestures](/docs/user/using-the-desktop#touch-gestures) work.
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
