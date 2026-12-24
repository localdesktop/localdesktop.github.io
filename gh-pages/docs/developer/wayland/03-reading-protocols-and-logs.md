---
title: Reading protocols and logs
description: How to read a Wayland protocol XML file, what stable, staging and unstable mean, where to look things up, and a real WAYLAND_DEBUG log of an app opening its window, explained line by line.
---

After this page you can look up any message in Wayland, and you can listen to what any app says to its compositor.

## A protocol is an XML file

Every interface is described in an XML file. Programs read these files to generate code, and people read them as the manual. Here is a small interface, without its descriptions and error numbers:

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

With the last page in mind, this is all you need to send any of these messages:

- `create_buffer` comes first, so it has the opcode 0. `destroy` is 1 and `resize` is 2. Events are counted separately, also from 0.
- The arguments go into the message in this order. Their types are the ones from the [table of kinds](/docs/developer/wayland/talking-to-the-compositor#a-message-byte-by-byte).
- `interface="wl_buffer"` says what the new object will be. In `wl_registry.bind` it is missing, and that is how you recognize the exception from the last page.
- `enum="wl_shm.format"` says where the meaning of the number is listed: in the enum `format` of the interface `wl_shm`.
- `type="destructor"` means that the object is gone after this message.

You will also meet these:

- `since="4"` on a message: it only exists if you bound version 4 or higher.
- `allow-null="true"` on an argument: 0 is allowed, and the description says what it means.
- `<enum name="error">`: the error numbers of this interface. When the compositor hangs up with "error 3 on object 10", this is where you find out what 3 means.

A library turns this into functions. In C, `wl_shm_pool.create_buffer` becomes `wl_shm_pool_create_buffer()`. In Rust it becomes `pool.create_buffer()`. If you know the protocol, you know the functions of every library.

## The descriptions matter

The files have long descriptions, and rules hide in them. Watch for these phrases:

- **"double-buffered"**: the request does nothing until you commit. The [next page](/docs/developer/wayland/showing-a-window) explains it.
- **"protocol error"**: do this wrong and the compositor hangs up.
- **"serial"**: the number of an event, which a request has to name. Sometimes it only says which event you answer. With input it proves that the user did something, see [Handling input](/docs/developer/wayland/handling-input#serials-proof-that-the-user-did-something).
- **"implementation-defined"** or "the compositor may": don't build on it.

## Where the files are

The core is one file, `wayland.xml`. It has surfaces, buffers, input and the clipboard. It has no windows (only `wl_shell`, an old attempt that nobody uses any more). They are in a separate file, because Wayland also runs in cars and on ticket machines, where nobody moves windows around.

Everything beyond the core is an extension. Most are in the collection [wayland-protocols](https://gitlab.freedesktop.org/wayland/wayland-protocols), in these folders:

| Folder | Meaning |
|---|---|
| `stable` | Finished. Changes only add things. Examples: `xdg-shell` (windows), `viewporter`, `linux-dmabuf` |
| `staging` | New, and open for feedback. A change that would break apps gets a new name |
| `unstable` | The old way of testing. Nothing new goes in, but many of these are in daily use, because renaming them would break apps |

So don't let the word "unstable" scare you. Typing with an on-screen keyboard goes through `text-input-unstable-v3` on nearly every desktop.

The first letters of a name tell you where it comes from:

| Prefix | From |
|---|---|
| `wl_` | The core |
| `xdg_` | Things for desktop windows |
| `wp_`, `ext_` | Other extensions: `wp_` for what most compositors need, `ext_` for what fits nowhere else |
| `zxdg_`, `zwp_` | The same, but they began in the unstable folder. Some are stable by now and have kept the z, such as `zwp_linux_dmabuf_v1` |
| `zwlr_`, `org_kde_` and others | Made for one family of compositors, here wlroots and KDE |

To look something up, open [wayland.app](https://wayland.app/protocols/). It has all these protocols on readable pages, and shows which compositors support which one.

## What does my compositor have?

`wayland-info` (in the package `wayland-utils`) does what our `globals` does, and also asks some of the globals for details. A part of what it prints on Local Desktop:

```text
interface: 'wl_seat',                                    version:  8, name:  8
	name: seat0
	capabilities: pointer keyboard
	keyboard repeat rate: 30
	keyboard repeat delay: 400
interface: 'wl_output',                                  version:  4, name:  9
	name: screen
	description: Local Desktop
	x: 0, y: 0, scale: 2,
	physical_width: 203 mm, physical_height: 127 mm,
	make: 'Local Desktop', model: 'Screen',
	subpixel_orientation: unknown, output_transform: normal,
	mode:
		width: 1920 px, height: 1200 px, refresh: 60.000 Hz,
		flags: current preferred
```

If an app misbehaves on one desktop only, compare the two lists first.

## Listening in

This is the most useful trick of all. Set `WAYLAND_DEBUG=1`, and libwayland prints every message of the app:

```bash
WAYLAND_DEBUG=1 weston-simple-shm
```

`weston-simple-shm` is a tiny test program that comes with Weston. A line of its log looks like this:

```text
[09:18:45.975275] {Default Queue}  -> wl_display#1.get_registry(new id wl_registry#2)
```

First the time, then a queue, which only matters if you use libwayland yourself. Then comes the part to read:

- **An arrow** means that the app sends it: a request. No arrow means that it arrives: an event.
- **`wl_display#1`** is the object, with its interface and id.
- **`new id wl_registry#2`** is an object that this message creates.

This works for every app that uses libwayland, so not for the ones we write by hand. To see both sides of ours, let the compositor print them: run `WAYLAND_DEBUG=server weston`, and start our program in there. In that log the arrows mark what the compositor sends.

Now the whole start of `weston-simple-shm`, up to its first picture on the screen. You don't have to understand every line yet, because the next pages are about exactly these messages. Only the time and the queue are cut off, and the events for globals that the app doesn't use.

It says hello, exactly like our own program:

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

It binds what it needs while the list is still coming in. The compositor offers `wl_compositor` version 6, the app takes version 1. The new object is `[unknown]` because the protocol file doesn't say what `bind` creates. The name in front of it does.

`delete_id(3)` seems to come too early. That is because libwayland handles the events of `wl_display` before all others that have arrived.

Now it asks for a second round trip:

```text
 -> wl_display#1.sync(new id wl_callback#3)
wl_display#1.delete_id(3)
wl_shm#5.format(0)
wl_shm#5.format(1)
wl_seat#7.capabilities(3)
 -> wl_seat#7.get_keyboard(new id wl_keyboard#8)
wl_callback#3.done(0)
```

Why again? Because some globals have something to say once they are bound. `wl_shm` lists the pixel formats it knows, and the seat says what it has: 3 is 1 for a pointer plus 2 for a keyboard. The number 3 is free again after `delete_id`, so the new callback has it too.

Next, the window:

```text
 -> wl_compositor#4.create_surface(new id wl_surface#3)
 -> xdg_wm_base#6.get_xdg_surface(new id xdg_surface#9, wl_surface#3)
 -> xdg_surface#9.get_toplevel(new id xdg_toplevel#10)
 -> xdg_toplevel#10.set_title("simple-shm")
 -> xdg_toplevel#10.set_app_id("org.freedesktop.weston.simple-shm")
 -> wl_surface#3.commit()
 -> wl_surface#3.damage(0, 0, 256, 256)
```

Three objects for one window, a title, and a commit without any picture. Number 3 is a surface now. In long logs, always check what a number stands for *at that moment*.

The compositor answers:

```text
wl_keyboard#8.keymap(1, fd 4, 77050)
xdg_toplevel#10.configure(0, 0, array[0])
xdg_surface#9.configure(5)
 -> xdg_surface#9.ack_configure(5)
```

The keymap is the answer to `get_keyboard`: a file with 77050 bytes that says what each key means. The `configure` events say "choose your own size", and the app agrees with `ack_configure`.

Only now it may show something:

```text
 -> wl_shm#5.create_pool(new id wl_shm_pool#11, fd 5, 262144)
 -> wl_shm_pool#11.create_buffer(new id wl_buffer#12, 0, 256, 256, 1024, 1)
 -> wl_shm_pool#11.destroy()
 -> wl_surface#3.attach(wl_buffer#12, 0, 0)
 -> wl_surface#3.damage(20, 20, 216, 216)
 -> wl_surface#3.frame(new id wl_callback#13)
 -> wl_surface#3.commit()
```

It passes a file with 262144 bytes, which is 256 x 256 pixels of 4 bytes. Hold the second line against the XML at the top of this page: the picture starts at 0, is 256 x 256 pixels big, has 1024 bytes per line, and the format 1.

This buffer goes on the surface, and the commit shows it. This is the moment when the window appears.

The compositor notices the new window:

```text
wl_display#1.delete_id(11)
xdg_toplevel#10.configure(0, 0, array[4])
xdg_surface#9.configure(6)
 -> xdg_surface#9.ack_configure(6)
wl_keyboard#8.enter(7, wl_surface#3, array[0])
wl_keyboard#8.modifiers(7, 0, 0, 0, 0)
```

The window gets the focus, and that takes two messages. The first is another `configure`, whose array now has 4 bytes. The log never shows what is in an array. Here it is one number that means "activated", so the app can draw itself as the active window. The second is `wl_keyboard.enter`: from now on, keys go to this surface.

Then the first picture has been on the screen, and the game starts again:

```text
wl_display#1.delete_id(13)
wl_buffer#12.release()
wl_callback#13.done(32157)
 -> wl_shm#5.create_pool(new id wl_shm_pool#11, fd 5, 262144)
```

`release` gives the memory back to the app. `done` says that it is a good moment to draw the next picture. The app draws it, and from here on the log repeats itself.

## Programs to test with

Weston comes with small programs that each show one thing. They are perfect for comparing compositors, and for reading logs, because there is no toolkit in between.

| Program | Shows |
|---|---|
| `weston-simple-shm` | A window with pixels from memory |
| `weston-simple-egl` | A window drawn by the graphics chip |
| `weston-eventdemo` | Prints every input event it gets |
| `weston-dnd` | Drag and drop |
| `weston-subsurfaces` | Surfaces inside a surface |
| `weston-terminal` | A small terminal, with menus and the clipboard |

`weston` itself is good for testing as well. On a Wayland desktop it opens in a window, and `weston --backend=headless` runs without any screen.
