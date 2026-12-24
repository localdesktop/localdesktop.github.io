---
title: From a key press to a pixel
description: What happens between a key press and a pixel, what Wayland is and is not, and what it replaced. The first page of a guide to Wayland for programmers who have never read anything about it.
---

After this page you will know which programs a key press passes through before a letter appears on your screen, and what the word Wayland means.

This is the first of nine pages. You need to know how to program, and nothing about Wayland. You also don't need Local Desktop, the project that this guide belongs to. It is an Android app that runs a Linux desktop, and it only turns up as an example, because its compositor is small enough to read.

On the way you will write a window without any Wayland library, then a compositor that shows it. Each takes about 200 lines of Rust, on top of another 200 that both share. Every program and every log in this guide really ran.

## One letter, from start to end

You press the H key in a text editor. This happens:

1. The keyboard tells the kernel, and the kernel writes "key 35 was pressed" to a file in `/dev/input`.
2. One program reads that file: the **compositor**. It knows all windows, and which one has the focus. It passes the key on to that app, and to no other.
3. The app looks up what key 35 means and adds an "h" to its text. Then it draws its window again, into a piece of its own memory.
4. The app tells the compositor: here is a new picture of my window, and this is the part that changed.
5. The compositor draws all windows into one big picture, and hands it to the kernel. The screen shows it when it refreshes the next time, which most screens do 60 times per second.

![The kernel tells the compositor about the key. The compositor tells the app that has the focus. The app draws a new picture and commits it. The compositor mixes all windows into one picture, and the kernel shows it.](/img/wayland/key-to-pixel.svg)

Look at the app in the middle of all this. It never touches the keyboard, and it never touches the screen. It only ever talks to one other program.

**Wayland is the language of that talk.** In the picture, that is every arrow between the compositor and the app. Green arrows lead from the app towards the screen, and black ones lead to the app. The other pictures in this guide use the same two colors.

## A protocol, not a program

Wayland is like HTTP: a set of rules for what two programs may say to each other. Nobody can start "the Wayland", and it can't crash. What you start is a compositor that speaks Wayland, and there are many of them, just like there are many web servers. GNOME has Mutter, KDE has KWin, and Sway and niri are for people who like their windows side by side.

That is why the question "does Wayland support this?" often has no answer. The better question is: does *this compositor* support it?

Two more words before we go on. The app is the **client**, and the compositor is the **server**. That can feel backwards, because the server runs on the machine in front of you. But it does what servers do: it owns something that many want to use, here the screen and the keyboard.

Most programmers never see any of this. A toolkit such as GTK, Qt or SDL speaks Wayland for them, and below it a C library called **libwayland** turns function calls into messages. We do without both, to see every byte. When you meet other names, look them up in the [who is who](/docs/developer/wayland/cheat-sheet#who-is-who) on the last page.

## What it replaced

Before Wayland there was X11, from 1987. Its **X server** owns the screen and the keyboard. Apps used to send it drawing commands, such as "a line from here to there" or "this text in that font". Where the windows go is not its business: that is the job of a second program, the **window manager**.

Then computers changed. Apps began to draw everything themselves, often on the graphics chip, and only sent finished pictures. People wanted shadows and see-through windows, so a third program came in, the **compositing manager**, which mixes the pictures of all windows into one. The X server was left in the middle, passing things around.

![In X11, apps talk to the X server, which talks to a window manager and a compositing manager. In Wayland, apps talk to one compositor that does all three jobs.](/img/wayland/x11-and-wayland.svg)

This has two problems that can't be fixed without breaking old apps:

- **Nobody knows when a picture is complete.** The size of a window, its frame and its content are changed by different programs at different times. That is the flicker you see when you resize a window in X11.
- **Everybody sees everything.** Any X11 app can read what you type in another app's window, and take pictures of it.

Wayland began in 2008 with a simple idea: make the compositing manager the server, and let it manage the windows too. One program does the three jobs, so nothing has to be passed around.

This has a price, too. Every compositor has to do all of it, so writing one is more work than writing a window manager for X11 was. And apps that relied on seeing everything, such as screenshot tools, need a new way. [Sharing between apps](/docs/developer/wayland/sharing-between-apps) shows it.

## What Wayland leaves out

- **Drawing.** There is no request to draw a line or a letter. Apps bring finished pictures.
- **Where your window is.** An app can't find out, and can't choose.
- **Other apps.** An app doesn't know which others are running.
- **Sound.** That is the job of PipeWire or PulseAudio.
- **How things look.** Themes and fonts belong to the apps, or to the libraries they use.

If you come from X11 or Windows, the second one will surprise you. Keep it in mind: it explains a lot of what follows.

## What you need to follow along

You need [Rust](https://rust-lang.org/tools/install/), and something that speaks Wayland:

- **A Linux desktop.** Run `echo $WAYLAND_DISPLAY`. If it prints something like `wayland-0`, you are ready. Arch Linux in Local Desktop is one too.
- **A Linux desktop with X11.** Log in to a Wayland session instead. Most desktops offer one on the login screen. Or install Weston, a small compositor for trying things out: up to version 16, `weston` opens a window with a Wayland desktop in it, and its terminal is the place to run your programs.
- **macOS.** It has no Wayland, but the compositor from [Building a compositor](/docs/developer/wayland/building-a-compositor) runs there, and draws into the terminal. When you have written the library on the next page, copy that compositor too. Run `export XDG_RUNTIME_DIR=$TMPDIR` in two terminals and start it in one of them. In the other, put `WAYLAND_DISPLAY=by-hand` in front of every command. This compositor never sends a new size, a mouse movement or a key, so you can compile those parts of the window, but not try them.

You can also just read. The next page starts with a socket and a handful of bytes.
