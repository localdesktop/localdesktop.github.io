---
title: Changing settings
description: Colors, sizes, the language, your name and password, and the settings that are in Android.
---

## Settings on the desktop

![The General page](/img/settings-general.webp#boxed)

| Setting | Good to know |
|---|---|
| **Dark mode** | Follows Android until you change it. Some apps, such as Kate, follow when you open them again. |
| **Accent color** | On Android 12 and newer, the first one is Android's own. |
| **Linux apps in English** | Only there if Android has another language. Dates and paper sizes stay Android's. |
| **Size** | Of text and buttons. Some apps are only sharp at 100%, 200% and 300%. |
| **Desktop folder** | Its files are [on the desktop](/docs/user/using-the-desktop#files-on-the-desktop). |
| **Volume** | The same as Android's |
| **Displays** | Only with [several monitors](/docs/user/using-an-external-display#several-monitors), with **Size** for each |
| **Keyboard** | [Shortcuts](/docs/user/using-a-physical-keyboard#shortcuts) and [layouts](/docs/user/using-a-physical-keyboard#layout) |
| **Mouse** | [Speed and direction](/docs/user/using-a-physical-keyboard#mouse-and-media-keys) |
| **Search** | [Dictionaries and extensions](/docs/user/searching#add-a-dictionary) |
| **Agents** | [What AI agents may do](/docs/user/working-with-agents) on the desktop |
| **Android apps in Applications** | On the page **Phone**. Search and the dock get them too. |
| **Hardware acceleration** | On the page **About**: whether Linux apps can use [the GPU](/docs/user/using-the-hardware#gpu), and if not, why |
| **Notifications on the phone** | On the page **Phone**. Shows those of Linux apps while the desktop is hidden. It is offered once, after the first one you missed. |

![Android apps in Applications, turned on](/img/settings-android-apps.webp#boxed)

![Android's apps, below those of Linux](/img/android-apps.webp#boxed)

![A notification of Kate in Android](/img/phone-notification.webp#boxed)

![The offer to show them on the phone](/img/notifications-offer.webp#boxed)

## Language

![Gwenview and Applications in German](/img/session-language.webp#boxed)

Linux apps speak Android's language. Some need a package, such as `firefox-i18n-de`.

![Linux apps in English](/img/session-english.webp#boxed)

**Chinese:** install `fcitx5-chinese-addons`, `fcitx5-gtk` and `fcitx5-qt`, then restart the desktop. Android's keyboard then only opens with **Keyboard**.

## Account

![Android asks before sudo runs](/img/account-sudo.webp#step) ![The Account page](/img/account-settings.webp#step)

- **`sudo`**, in front of a command, lets it change the system. It asks for the lock of your phone. Cancel to type your password instead, which doesn't show.
- **Without a lock on the phone**, only the password works.
- **New password:** asks for the lock too, never for the old password. `root` gets the same.
- **Name:** changes with the next start. Your home folder moves along, and the old path still works.
- **The desktop doesn't start?** Change both in the [settings in Android](#settings-in-android).

## Settings in Android

You [choose the desktop](/docs/user/choosing-a-desktop#switch-to-another-one) here, also when it doesn't start. From the desktop: **Settings** > **General** > **More in Android settings**. From Android:

![Touch and hold the icon](/img/settings-step-1.webp#step) ![Additional settings in the app](/img/settings-step-2.webp#step)

![The settings in Android](/img/settings-android.webp#boxed)

**Restore defaults** only changes the wireless display.
