---
title: Cheat sheet
description: Wayland on one page. The messages of a window in order, protocol errors and what they mean, common symptoms and their causes, tools and environment variables, a glossary, who is who, and good things to read next.
---

Everything you will want to look up again, on one page.

## The life of a window

1. `wl_display.get_registry`, `wl_display.sync`: wait for `done`, then you know all globals.
2. `wl_registry.bind`: `wl_compositor`, `wl_shm`, `xdg_wm_base`, `wl_seat`.
3. `create_surface`, `get_xdg_surface`, `get_toplevel`, `set_title`.
4. `wl_surface.commit`, without a picture.
5. Wait for `xdg_toplevel.configure` and `xdg_surface.configure`, send `ack_configure`.
6. `attach`, `damage_buffer`, `frame`, `commit`: the window appears.
7. At each `wl_callback.done`, if something has changed: draw into a free buffer, then step 6 again.
8. At each new `configure`: remember the size, `ack_configure`, and use it in step 6.
9. Always answer `ping` with `pong`.

## Errors, and what they mean

After an error the compositor hangs up. The mistake is in a request that you sent *before*, so look at the end of the `WAYLAND_DEBUG=1` log. Each text here is from a real compositor (Weston 16), to which we sent the mistake on purpose. Others word them differently, but the object and the code are nearly always the same.

| Object, code, text | What happened |
|---|---|
| `wl_display`, 0: "invalid object 444" | There is no such object. Often it was already destroyed |
| `wl_display`, 1: "invalid method 77, object wl_surface#7" | A wrong opcode |
| `wl_display`, 1: "invalid version for wl_surface#5.damage_buffer (3, need at least 4)" | A request from a newer version than you bound |
| `wl_display`, 1: "invalid arguments for wl_surface#7.damage" | Too few or wrong arguments, or a new id that leaves a gap or is still in use |
| `wl_registry`, 0: "invalid version for global wl_compositor (1): expected at most 7, got 99" | You bound a higher version than the compositor offers |
| `wl_shm_pool`, 1: "invalid width, height or stride (100x100, 400)" | The buffer doesn't fit into the pool |
| `wl_surface`, 0: "buffer scale must be at least one ('0' specified)" | A scale of 0. Often the app divided by something it didn't know yet |
| `xdg_surface`, 1: "xdg_surface must have a role" | You forgot `get_toplevel` or `get_popup` |
| `xdg_surface`, 3: "xdg_surface has never been configured" | You showed a picture before you answered the first `configure` with `ack_configure` |
| `xdg_wm_base`, 4: "Wrong configure serial: 12345" | `ack_configure` with a serial that never came, or that you already used. The protocol file has another code for it, `xdg_surface`, 4, so you may see that one too |

Two more come from the libraries of the app, not from the compositor:

- **"Broken pipe"**: the connection is gone. Either the compositor ended, or it hung up because of an error. Look for that error above this line.
- **"Error 22 (Invalid argument) dispatching to Wayland display"**: libwayland is confused by a message. We saw it when an app went on although a global was missing.

## It doesn't work, and there is no error

| What you see | Look at this first |
|---|---|
| No window at all | Is there a commit after `get_toplevel`? Do you wait for `configure`, answer it, and then `attach` and commit? With libwayland: do you call `wl_display_flush` or `wl_display_dispatch`? Until then your requests wait in memory |
| Only the first picture ever shows | Is there `damage`? Does each picture ask for a new `frame` *before* its commit? |
| The app hangs while its window is hidden | It waits for a frame callback, which comes late or never |
| Half of a picture is old | It draws into a buffer that hasn't been released |
| Blurred text | It ignores the scale |
| Wrong letters | It forgets to add 8 to the key code, or ignores the keymap |
| A menu closes at once | The serial of `grab` is too old, or belongs to another event |
| Copying does nothing | No focus and so no serial, or the app ended too early |
| It fails on one desktop only | Compare the output of `wayland-info` on both |

## Tools and variables

| Name | What it does |
|---|---|
| `WAYLAND_DEBUG=1` | Prints every message of a program that uses libwayland. `client` or `server` limits it to one side |
| `WAYLAND_DISPLAY` | The name of the socket, or its full path. Change it to use another compositor |
| `XDG_RUNTIME_DIR` | The folder of the socket |
| `wayland-info` | Lists the globals with details |
| `weston` | Another compositor to compare with, in a window or with `--backend=headless` |
| `weston-eventdemo` | Prints input events |
| `GDK_BACKEND=wayland`, `QT_QPA_PLATFORM=wayland` | Make a GTK or Qt app use Wayland, or fail |
| `wl-copy`, `wl-paste --list-types` | Set the clipboard, and see what is offered |

## Glossary

- **App ID**: a name like `org.example.Editor`. The desktop uses it to find the icon and to group windows.
- **Buffer**: a finished picture, in memory that both sides can see.
- **Client**: the app.
- **Commit**: makes all changes to a surface current, in one step.
- **Compositor**: the program that owns the screen and the keyboard, and shows all windows. The server.
- **Configure**: the compositor proposes a size and states. The app answers with `ack_configure` and a commit.
- **Damage**: the part of a surface that has changed.
- **Decoration**: the title bar and the edges of a window. Drawn by the app (client-side) or by the compositor (server-side).
- **dmabuf**: a file descriptor for memory of the graphics chip.
- **Event**: a message from the compositor to the app.
- **File descriptor, fd**: the number of an open file. It can be passed through a socket.
- **Frame callback**: tells the app that it is a good time to draw.
- **Global**: something the compositor offers from the start, listed by the registry.
- **Interface**: the type of an object. It says which messages the object understands.
- **Keymap**: the text that says which key types which letter.
- **Offer**: what an app has put on the clipboard or drags along. Nothing is copied until somebody asks.
- **Opcode**: the number of a message within its interface.
- **Output**: a screen.
- **Popup**: a menu, tooltip or anything else short-lived that belongs to a window.
- **Portal**: a service of the desktop that asks the user first, and then does what Wayland refuses, for example take a screenshot.
- **Positioner**: rules for where a popup goes.
- **Request**: a message from the app to the compositor.
- **Role**: what a surface is used for: window, popup, subsurface, mouse pointer.
- **Round trip**: a `sync` and the wait for its answer.
- **Seat**: one person's pointer, keyboard and touchscreen.
- **Serial**: a number on an event. A request brings it back to say which event it answers, or to prove that the user did something.
- **Surface**: a rectangle that can show a buffer.
- **Toplevel**: a normal window.
- **Xwayland**: an X server for old apps, which is a Wayland app itself.

## Who is who

| Name | What it is |
|---|---|
| Mutter, KWin, Sway, niri | Compositors. Mutter belongs to GNOME, KWin to KDE Plasma |
| Weston | The compositor of the Wayland project itself, for trying things out |
| wlroots, Smithay | Libraries for writing a compositor, in C and in Rust. Sway uses wlroots, niri uses Smithay |
| libwayland | The C library that turns function calls into messages and back. Nearly all apps and compositors use it, but nobody has to |
| wayland-protocols | A collection of protocol files, for everything the core of Wayland doesn't have |
| GTK, Qt, SDL, winit | Toolkits. They speak Wayland for the app, so most app developers never see it |
| Mesa, EGL, Vulkan | The graphics drivers and their interfaces. They hand pictures from the graphics chip to the compositor |
| libinput, xkbcommon | Help compositors with mice and touchpads, and everybody with keyboard layouts |
| Xwayland | An X server that is a Wayland app. It lets old X11 apps run on a Wayland desktop |

## What to read next

- [wayland.app](https://wayland.app/protocols/): all protocols on readable pages. Keep it open while you work.
- [The Wayland Protocol, by Drew DeVault](https://wayland-book.com/): a short book with examples in C and libwayland. Read it if you want to use the library.
- [The official documentation](https://wayland.freedesktop.org/docs/book/): the exact rules. Its [chapter on the wire format](https://wayland.freedesktop.org/docs/book/Protocol.html) is what our `send` and `receive` follow.
- [wayland-protocols](https://gitlab.freedesktop.org/wayland/wayland-protocols): the files themselves, and how a new protocol comes to life.
- [Writing a Wayland rendering loop](https://emersion.fr/blog/2018/wayland-rendering-loop/), [Introduction to damage tracking](https://emersion.fr/blog/2019/intro-to-damage-tracking/) and [Wayland clipboard and drag & drop](https://emersion.fr/blog/2020/wayland-clipboard-drag-and-drop/): three short articles by a maintainer of wlroots.
- [tinywl](https://gitlab.freedesktop.org/wlroots/wlroots/-/tree/master/tinywl) (C) and [smallvil](https://github.com/Smithay/smithay/tree/master/smallvil) (Rust): small compositors that draw real windows, made for reading.
- [The Linux graphics stack](https://blog.mecheye.net/2012/06/the-linux-graphics-stack/): what is below Wayland, from the kernel to OpenGL. Old, and still the best overview.
- [Explanations of X](https://magcius.github.io/xplain/article/): X11, with examples that you can play with. Good for understanding why Wayland is the way it is.
