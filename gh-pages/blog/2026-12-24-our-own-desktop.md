---
title: Local Desktop has a desktop of its own 🐻‍❄️
description: Choose the desktop environment you want, or take the built-in one, a new compositor made for Local Desktop and written in Rust.
authors: teddy
tags: [for-user, desktop-environment, rust, wayland, touch]
image: /img/blog/own-desktop.webp
---

![Three windows on the new desktop: RS Code with the source code of Local Desktop, Settings, and the Android folders in Files](/img/blog/own-desktop.webp#boxed)

If you followed our development, you will have noticed that we have been indecisive about which desktop environment to use: once it was Xfce, then LXQt, then KDE Plasma... Now you choose the one you want. And we offer one that is built in: a new compositor made for Local Desktop, so that everything between Android and Linux feels more natural and performs better: files, copy and paste, the keyboard, the volume, dark mode, the network, the battery percentage and wireless display.

<!-- truncate -->

Setup asks for the desktop, your username and password, and the apps to start with. The apps are installed while you already use the desktop, and a notification tells you when each one is ready. This is how it looks on a phone:

| | | | |
|---|---|---|---|
| ![Choose a desktop](/img/blog/own-desktop-setup-desktop.webp) Choose a desktop | ![Create your account](/img/blog/own-desktop-setup-account.webp) Create your account | ![Choose apps](/img/blog/own-desktop-setup-apps.webp) Choose apps | ![Get told when they are ready](/img/blog/own-desktop-apps-ready.webp) Get told when they are ready |
| ![All apps](/img/blog/own-desktop-phone.webp) All apps | ![Terminal, with extra keys](/img/phone-terminal.webp) Terminal, with extra keys | ![All open windows](/img/phone-windows.webp) All open windows | ![Status menu](/img/phone-status.webp) Status menu |
| ![Claude Desktop](/img/blog/own-desktop-app-claude.webp) Claude Desktop | ![OpenCode](/img/blog/own-desktop-app-opencode.webp) OpenCode | ![Wireless display](/img/wireless-display.webp) Wireless display | ![KDE Plasma instead](/img/blog/own-desktop-plasma.webp) KDE Plasma instead |

And on a tablet or a big screen:

| | |
|---|---|
| ![RS Code](/img/blog/own-desktop-rs-code.webp) RS Code | ![Your Android folders in Files](/img/storage-usage.webp) Your Android folders in Files |
| ![Files and Kate](/img/desktop.webp) Files and Kate | ![Settings](/img/settings-desktop.webp) Settings |

## Less running, less memory

Right after starting, with no apps open:

| Desktop | Memory | Processes |
|---|---|---|
| **Local Desktop** | 115 MB | 11 |
| LXQt | 391 MB | 21 |
| MATE | 534 MB | 25 |
| Xfce | 541 MB | 24 |
| KDE Plasma | 973 MB | 27 |
| GNOME | 1,085 MB | 30 |

We started each one at least three times on the same Android tablet emulator, counted everything that belongs to the app, and took the middle value. Your numbers will be different, but the gap should stay. The processes matter too: Android 12 and newer close apps that start more than 32, unless you [turn that limit off](/docs/user/getting-started#read-this-if-you-use-android-12-or-newer).

![Local Desktop, KDE Plasma and GNOME, then MATE, LXQt and Xfce](/img/blog/own-desktop-all-six.webp)

You can [switch to another one](/docs/user/choosing-a-desktop#switch-to-another-one) at any time, and your files and apps stay.

## How it works

One process does it all: it speaks Wayland to the Linux apps, manages the windows, and draws the bar, the dock and our own apps with [egui](https://github.com/emilk/egui). When nothing changes on the screen, it draws nothing.

On the way there, we replaced most of the big libraries we used before with small pieces that do just what we need. If you want to know how, or learn how Wayland works in general, there are two new parts in the developer manual: [a guide to Wayland](/docs/developer/wayland/from-a-key-press-to-a-pixel), which you can read without knowing anything about Local Desktop, and [Inside Local Desktop](/docs/developer/inside/starting-up).

## What doesn't work yet

- Old X11 apps can't receive files you drag onto them.
- There is no calendar in the bar, and you can't choose a wallpaper.

## What's more

We replaced all the components we used to patch with our own code, released our PRoot as a Rust crate, [proot-rs](https://crates.io/crates/proot-rs), and things are way faster now.

Tell us what you think on [GitHub](https://github.com/localdesktop/localdesktop.github.io/issues). Happy hacking! 👋
