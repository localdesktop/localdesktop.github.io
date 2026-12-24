---
title: Local Desktop has a desktop of its own 🐻‍❄️
description: Xfce is no longer the default. Local Desktop now comes with its own desktop, written in Rust, that is made for touch and draws everything itself.
authors: teddy
tags: [for-user, desktop-environment, rust, wayland, touch]
image: /img/blog/own-desktop.webp
---

![RS Code on the new desktop, with the source code of Local Desktop open](/img/blog/own-desktop.webp#boxed)

That's Local Desktop on Android, with its own source code open in [RS Code](/docs/user/app-compatibility/vs-code-in-rust), a rewrite of VS Code in Rust. The bar at the top, the dock, the window frame and the wallpaper aren't Xfce any more. We wrote them ourselves, also in Rust.

<!-- truncate -->

## Why another desktop?

Xfce is a good desktop, for a PC. On Android, we kept working around it:

- It was made for a mouse. Small buttons, thin window edges, and menus that expect a right click.
- To notice that you tapped a text field, it needed a second on-screen keyboard inside Linux.
- It draws its own picture of the desktop, and then our app drew that picture again.
- Each panel, daemon and tray icon is another process, and Android 12 and newer kills apps that start too many.

Our app already had a Wayland compositor, the part that puts windows on the screen. So instead of running a desktop inside it, we made it the desktop.

## What you get

**A menu bar and a dock.** The menus of the app you use are at the top of the screen, and your open apps are in the dock. That leaves more of a small screen to the app itself.

**Touch that makes sense.** Tap to click, hold for a right click, two fingers to scroll, pinch to zoom. Tap a text field and Android's own keyboard slides up, with your language, your autocorrect and your emoji. The window moves up only as far as it has to, so you see what you type.

**A normal user from the start.** Setup asks for a username and a password while Linux downloads in the background. No more working as `root`, and no guide to follow before `yay`, VS Code or Chromium work.

**Apps to start with.** Files, Terminal and Settings are part of Local Desktop and open at once. For the rest there are KDE's apps: Kate for text, Okular for documents, Gwenview for pictures, Ark for archives and KCalc.

**Drag and drop with Android.** Put Local Desktop next to another app in split screen, and drag a photo from your gallery into a folder, or a file from Files into a chat. Copy and paste works for text and images too.

**Your colors.** Pick an accent color, dark or light mode, and whether the window buttons are on the right like in Windows or on the left like on a Mac. Linux apps follow.

![All apps on a phone](/img/blog/own-desktop-phone.webp#step) ![The Terminal with extra keys](/img/phone-terminal.webp#step)

## Less running, less memory

Right after starting, with no apps open:

| | Xfce | The new desktop |
|---|---|---|
| Processes | 28 | 12 |
| Memory | 632 MB | 151 MB |

We measured both on the same Android tablet emulator, with everything counted that belongs to the app. Your numbers will be different, but the gap should stay.

## How it works

One process does it all: it speaks Wayland to the Linux apps, manages the windows, and draws the bar, the dock and our own apps with [egui](https://github.com/emilk/egui). When nothing changes on the screen, it draws nothing.

On the way there, we replaced most of the big libraries we used before with small pieces that do just what we need. If you want to know how, or learn how Wayland works in general, there are two new parts in the developer manual: [a guide to Wayland](/docs/developer/wayland/from-a-key-press-to-a-pixel), which you can read without knowing anything about Local Desktop, and [Inside Local Desktop](/docs/developer/inside/starting-up).

## What doesn't work yet

- Old X11 apps can't receive files you drag onto them.
- There is no calendar in the bar, and you can't choose a wallpaper.
- So far we tested it on emulators. Your device may do something we haven't seen.

## Updating

Your Linux system, your apps and your files stay. After the update, Local Desktop asks you for an account if you never made one, and installs what the new desktop needs.

And if you prefer another desktop, there are five more: KDE Plasma, GNOME, MATE, LXQt and Xfce. You can [switch in the settings](/docs/user/choosing-a-desktop#switch-to-another-one).

Tell us what you think on [GitHub](https://github.com/localdesktop/localdesktop.github.io/issues). Happy hacking! 👋
