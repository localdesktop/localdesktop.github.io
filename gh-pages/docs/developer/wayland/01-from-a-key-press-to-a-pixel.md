---
title: From a key press to a pixel
description: What happens between a key press and a pixel, what Wayland is and is not, and what it replaced. The first of nine pages for programmers who have never read anything about Wayland.
---

Nine pages, for programmers who have never heard of Wayland. You write a window without any Wayland library, then a compositor that shows it: about 200 lines of Rust each, and 200 more that both share. Every program and every log here really ran.

Some of them ran on Local Desktop, an Android app that shows Linux apps on a compositor of its own. You don't need it.

## One letter, from start to end

You press H in a text editor.

![The way of a key press to the screen](/img/wayland/key-to-pixel.svg)

- **The compositor** is the only program that reads the keyboard. It knows all windows, and which one has the focus. No other app hears of the key.
- **The app** never touches the keyboard or the screen. It only ever talks to the compositor.
- **Wayland is the language of that talk:** every arrow between those two.

Most screens refresh 60 times per second.

## A protocol, not a program

Wayland is like HTTP: rules for what two programs may say to each other. Nobody can start "the Wayland", and it can't crash. What you start is a compositor that speaks it. GNOME has Mutter, KDE has KWin, and Sway and niri are for people who like their windows side by side.

So "does Wayland support this?" often has no answer. Ask: does *this compositor* support it?

The app is the **client**, the compositor is the **server**. That can feel backwards, because the server runs on the machine in front of you. But it does what servers do: it owns something that many want to use.

Most programmers never see any of this. A toolkit such as GTK, Qt or SDL speaks Wayland for them, and below it a C library, **libwayland**, turns function calls into messages. We do without both, to see every byte. Other names are in the [who is who](/docs/developer/wayland/cheat-sheet#who-is-who).

## What it replaced

![X11 needs three programs, Wayland needs one](/img/wayland/x11-and-wayland.svg)

X11 is from 1987. Apps used to send its server drawing commands, such as "a line from here to there". Today they draw everything themselves and send finished pictures, which the X server only passes around.

Two problems can't be fixed without breaking old apps:

- **Nobody knows when a picture is complete.** Different programs change the size of a window, its frame and its content at different times. That is the flicker when you resize a window in X11.
- **Everybody sees everything.** Any app can read what you type in another window, and take pictures of it.

Wayland, begun in 2008, gives the three jobs to one program. The price: every compositor has to do all of them, and apps that relied on seeing everything, such as screenshot tools, [need a new way](/docs/developer/wayland/sharing-between-apps#what-wayland-refuses-to-do).

## What Wayland leaves out

- **Drawing.** There is no request for a line or a letter. Apps bring finished pictures.
- **Where your window is.** An app can't find out, and can't choose. This explains a lot of what follows.
- **Other apps.** An app doesn't know which others are running.
- **Sound.** That is the job of PipeWire or PulseAudio.
- **How things look.** Themes and fonts belong to the apps and their toolkits.

## What you need to follow along

[Rust](https://rust-lang.org/tools/install/), and something that speaks Wayland:

- **Linux:** `echo $WAYLAND_DISPLAY` prints something like `wayland-0`. If it prints nothing, you are in an X11 session. Most desktops offer a Wayland one on the login screen.
- **macOS:** the compositor from [Building a compositor](/docs/developer/wayland/building-a-compositor#the-other-side-of-the-socket) runs there, and draws into the terminal. Copy it as soon as you have the library from the next page. It never sends a new size, a mouse movement or a key, so those parts of the window compile, but you can't try them.
