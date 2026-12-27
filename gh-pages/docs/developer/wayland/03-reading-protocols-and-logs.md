---
title: Reading protocols and logs
description: How to read a Wayland protocol XML file, what stable, staging and unstable mean, where to look things up, and a real WAYLAND_DEBUG log of an app opening its window, step by step.
---

## A protocol is an XML file

Programs read it to generate code, people read it as the manual. Here is a small interface, without its descriptions and error numbers:

```xml
<interface name="wl_shm_pool" version="3">
  <request name="create_buffer">
    <arg name="id" type="new_id" interface="wl_buffer"/>
    <arg name="offset" type="int"/>
    <arg name="width" type="int"/>
    <arg name="height" type="int"/>
    <arg name="stride" type="int"/>
    <arg name="format" type="uint" enum="wl_shm.format"/>
  </request>
  <request name="destroy" type="destructor"/>
  <request name="resize">
    <arg name="size" type="int"/>
  </request>
</interface>
```

This is all you need to send any of these messages:

- **Order:** `create_buffer` comes first, so its opcode is 0. `destroy` is 1 and `resize` is 2. Events are counted separately, also from 0.
- **`type`:** one of the [kinds of arguments](/docs/developer/wayland/talking-to-the-compositor#a-message-byte-by-byte).
- **`interface="wl_buffer"`:** what the new object will be. In `wl_registry.bind` it is missing.
- **`enum="wl_shm.format"`:** the numbers are listed in the enum `format` of the interface `wl_shm`.
- **`type="destructor"`:** the object is gone after this message.

You will also meet these:

- **`since="4"`:** the message only exists if you bound version 4 or higher.
- **`allow-null="true"`:** 0 is allowed, and the description says what it means.
- **`<enum name="error">`:** the error numbers. When the compositor hangs up with "error 3 on object 10", look here.

A library turns this into functions. `wl_shm_pool.create_buffer` is `wl_shm_pool_create_buffer()` in C, and `pool.create_buffer()` in Rust.

Rules hide in the descriptions. Watch for these phrases:

- **"double-buffered":** the request does nothing [until you commit](/docs/developer/wayland/showing-a-window#nothing-happens-until-you-commit).
- **"protocol error":** do this wrong, and the compositor hangs up.
- **"serial":** the number of an event, which a request has to name. It says which event you answer, or [proves that the user did something](/docs/developer/wayland/handling-input#serials-proof-that-the-user-did-something).
- **"implementation-defined"**, or "the compositor may": don't build on it.

## Where the files are

The core is one file, `wayland.xml`. It has surfaces, buffers, input and the clipboard. It has no windows, because Wayland also runs in cars and on ticket machines. (`wl_shell` in it is an old attempt that nobody uses.)

Everything beyond the core is an extension. Most are in the collection [wayland-protocols](https://gitlab.freedesktop.org/wayland/wayland-protocols):

| Folder | Meaning |
|---|---|
| `stable` | Finished. Changes only add things. Examples: `xdg-shell` (windows), `viewporter`, `linux-dmabuf` |
| `staging` | New, and open for feedback. A change that would break apps gets a new name |
| `unstable` | The old way of testing. Nothing new goes in, but many are in daily use, such as `text-input-unstable-v3` for on-screen keyboards |

| Prefix | From |
|---|---|
| `wl_` | The core |
| `xdg_` | Things for desktop windows |
| `wp_`, `ext_` | Other extensions: `wp_` for what most compositors need, `ext_` for what fits nowhere else |
| `zxdg_`, `zwp_` | The same, but they began in the unstable folder. Some are stable by now and kept the z, such as `zwp_linux_dmabuf_v1` |
| `zwlr_`, `org_kde_` and others | Made for one family of compositors, here wlroots and KDE |

[wayland.app](https://wayland.app/protocols/) has all of them on readable pages, and shows which compositors support which one.

## What does my compositor have?

`wayland-info` (in the package `wayland-utils`) lists the globals, and asks some of them for details:

```text
interface: 'wl_seat',                                    version:  8, name:  8
	name: seat0
	capabilities: pointer keyboard
	keyboard repeat rate: 30
	keyboard repeat delay: 400
```

If an app misbehaves on one desktop only, compare the two lists first.

## Listening in

Set `WAYLAND_DEBUG=1`, and libwayland prints every message of the app:

```bash
WAYLAND_DEBUG=1 weston-simple-shm
```

`weston-simple-shm` is a tiny test program that comes with Weston. A line of its log:

```text
[09:18:45.975275] {Default Queue}  -> wl_display#1.get_registry(new id wl_registry#2)
```

- **The queue** only matters if you use libwayland yourself.
- **An arrow** means that the app sends it: a request. No arrow means that it arrives: an event.
- **`wl_display#1`** is the object, with its interface and id.
- **`new id wl_registry#2`** is an object that this message creates.

This is the whole start, up to the first picture on the screen. Only the time, the queue, and the globals that the app doesn't use are cut off. You don't have to understand every line yet: the next pages are about exactly these messages.

<Talk left="weston-simple-shm" right="the compositor">

```text
 -> wl_display#1.get_registry(new id wl_registry#2)
 -> wl_display#1.sync(new id wl_callback#3)
wl_display#1.delete_id(3)
wl_registry#2.global(1, "wl_compositor", 6)
 -> wl_registry#2.bind(1, "wl_compositor", 1, new id [unknown]#4)
wl_registry#2.global(3, "wl_shm", 1)
 -> wl_registry#2.bind(3, "wl_shm", 1, new id [unknown]#5)
wl_registry#2.global(7, "xdg_wm_base", 6)
 -> wl_registry#2.bind(7, "xdg_wm_base", 1, new id [unknown]#6)
wl_registry#2.global(8, "wl_seat", 8)
 -> wl_registry#2.bind(8, "wl_seat", 1, new id [unknown]#7)
wl_callback#3.done(0)
```

The same hello as from our own program. The compositor offers `wl_compositor` version 6, the app takes version 1. The new object is `[unknown]` because the protocol file doesn't say what `bind` creates.

`delete_id(3)` seems to come too early. libwayland handles the events of `wl_display` before all others that have arrived.

```text
 -> wl_display#1.sync(new id wl_callback#3)
wl_display#1.delete_id(3)
wl_shm#5.format(0)
wl_shm#5.format(1)
wl_seat#7.capabilities(3)
 -> wl_seat#7.get_keyboard(new id wl_keyboard#8)
wl_callback#3.done(0)
```

A second round trip, because some globals have something to say once they are bound. `wl_shm` lists the pixel formats it knows. The seat says what it has: 3 is 1 for a pointer plus 2 for a keyboard.

```text
 -> wl_compositor#4.create_surface(new id wl_surface#3)
 -> xdg_wm_base#6.get_xdg_surface(new id xdg_surface#9, wl_surface#3)
 -> xdg_surface#9.get_toplevel(new id xdg_toplevel#10)
 -> xdg_toplevel#10.set_title("simple-shm")
 -> xdg_toplevel#10.set_app_id("org.freedesktop.weston.simple-shm")
 -> wl_surface#3.commit()
 -> wl_surface#3.damage(0, 0, 256, 256)
```

Three objects for one window, a title, and a commit without a picture. Number 3 was a callback, and is a surface now. In long logs, always check what a number stands for *at that moment*.

```text
wl_keyboard#8.keymap(1, fd 4, 77050)
xdg_toplevel#10.configure(0, 0, array[0])
xdg_surface#9.configure(5)
 -> xdg_surface#9.ack_configure(5)
```

The keymap is the answer to `get_keyboard`: a file with 77050 bytes that says what each key means. The two `configure` say "choose your own size", and the app agrees.

```text
 -> wl_shm#5.create_pool(new id wl_shm_pool#11, fd 5, 262144)
 -> wl_shm_pool#11.create_buffer(new id wl_buffer#12, 0, 256, 256, 1024, 1)
 -> wl_shm_pool#11.destroy()
 -> wl_surface#3.attach(wl_buffer#12, 0, 0)
 -> wl_surface#3.damage(20, 20, 216, 216)
 -> wl_surface#3.frame(new id wl_callback#13)
 -> wl_surface#3.commit()
```

A file with 262144 bytes: 256 x 256 pixels of 4 bytes. Hold the second line against the XML above: the picture starts at 0, is 256 x 256 pixels big, has 1024 bytes per line, and the format 1. With the commit, the window appears.

```text
wl_display#1.delete_id(11)
xdg_toplevel#10.configure(0, 0, array[4])
xdg_surface#9.configure(6)
 -> xdg_surface#9.ack_configure(6)
wl_keyboard#8.enter(7, wl_surface#3, array[0])
wl_keyboard#8.modifiers(7, 0, 0, 0, 0)
```

The window gets the focus. The log never shows what is in an array. These 4 bytes are the number for "activated": draw yourself as the active window. After `wl_keyboard.enter`, keys go to this surface.

```text
wl_display#1.delete_id(13)
wl_buffer#12.release()
wl_callback#13.done(32157)
 -> wl_shm#5.create_pool(new id wl_shm_pool#11, fd 5, 262144)
```

`release` gives the memory back to the app. `done` says that it is a good moment to draw the next picture. From here on, the log repeats itself.

</Talk>

Programs without libwayland, such as ours, print nothing. But the compositor can: run `WAYLAND_DEBUG=server weston`, and start the program in its terminal. In that log, the arrows mark what *the compositor* sends.

## Programs to test with

These come with Weston. Each shows one thing, without a toolkit in between.

| Program | Shows |
|---|---|
| `weston-simple-shm` | A window with pixels from memory |
| `weston-simple-egl` | A window drawn by the graphics chip |
| `weston-eventdemo` | Every input event it gets, as text |
| `weston-dnd` | Drag and drop |
| `weston-subsurfaces` | Surfaces inside a surface |
| `weston-terminal` | A small terminal, with menus and the clipboard |
