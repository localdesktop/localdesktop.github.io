---
title: Building a compositor
description: A Wayland compositor in fewer than 200 lines of Rust that shows real apps in a terminal, then what a real one needs. Which globals apps can't live without, the main loop, focus, menus, frame pacing and X11 apps, with Local Desktop as the example.
---

After this page you have a compositor of your own, and you know what is still missing until Firefox runs in it.

## The other side of the socket

Everything you know about apps works in the other direction, too. The compositor receives requests and sends events, and the messages look the same. So we can use our library again.

A compositor needs a place to show windows. A real one takes over the screen or, as Local Desktop does, lives in an Android app. Ours draws with colored characters into the terminal it runs in. That is no joke: it shows real Wayland apps, at 80 x 54 "pixels".

This is the start of `src/bin/compositor.rs`:

```rust title="src/bin/compositor.rs"
use std::{
    collections::HashMap,
    env,
    fs::{self, File},
    os::unix::{fs::FileExt, net::UnixListener},
    path::PathBuf,
    rc::Rc,
    thread::sleep,
    time::{Duration, Instant},
};

use by_hand::{Arg::*, Wire};

const GLOBALS: [(&str, u32); 3] =
    [("wl_compositor", 4), ("wl_shm", 1), ("xdg_wm_base", 1)];

struct Buffer {
    file: Rc<File>,
    offset: i32,
    width: i32,
    height: i32,
    stride: i32,
}

fn main() {
    let directory = env::var_os("XDG_RUNTIME_DIR");
    let directory = directory.expect("XDG_RUNTIME_DIR is not set");
    let path = PathBuf::from(directory).join("by-hand");
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path).unwrap();
    println!("Listening on {}", path.display());
    for socket in listener.incoming() {
        serve(Wire::new(socket.unwrap()));
    }
}
```

It offers three globals, the least with which an app can open a window. It listens on a socket called `by-hand`, and serves one app at a time.

Now the conversation. First the greeting, which you know from the other side:

```rust title="src/bin/compositor.rs"
/// Speaks with one app until it leaves.
fn serve(mut wire: Wire) {
    let start = Instant::now();
    let mut pools = HashMap::new();
    let mut buffers = HashMap::new();
    let (mut xdg_surface, mut toplevel) = (0, 0);
    let mut configured = false;
    let mut attached = None;
    let mut callbacks = Vec::new();

    while let Some(mut request) = wire.receive() {
        let object = request.object;
        match (request.interface, request.opcode) {
            // wl_display.sync
            ("wl_display", 0) => {
                let callback = request.uint();
                // wl_callback.done
                wire.send(callback, 0, &[Uint(0)]);
                // wl_display.delete_id
                wire.send(1, 1, &[Uint(callback)]);
            }
            // wl_display.get_registry
            ("wl_display", 1) => {
                let registry = request.uint();
                wire.objects.insert(registry, "wl_registry");
                for (name, global) in GLOBALS.iter().enumerate() {
                    let (interface, version) = *global;
                    let name = Uint(name as u32);
                    let args = [name, Text(interface), Uint(version)];
                    // wl_registry.global
                    wire.send(registry, 0, &args);
                }
            }
            // wl_registry.bind
            ("wl_registry", 0) => {
                let (interface, _) = GLOBALS[request.uint() as usize];
                let (_text, _version) = (request.text(), request.uint());
                let id = request.uint();
                wire.objects.insert(id, interface);
                if interface == "wl_shm" {
                    // wl_shm.format: argb8888
                    wire.send(id, 0, &[Uint(0)]);
                    // wl_shm.format: xrgb8888
                    wire.send(id, 0, &[Uint(1)]);
                }
            }
```

Look at `sync`: the whole secret of the round trip is one answer. It only works because we handle every message in order.

Next, the objects of a window. We mostly have to remember what each number is:

```rust title="src/bin/compositor.rs"
            // wl_compositor.create_surface
            ("wl_compositor", 0) => {
                wire.objects.insert(request.uint(), "wl_surface");
            }
            // xdg_wm_base.get_xdg_surface
            ("xdg_wm_base", 2) => {
                xdg_surface = request.uint();
                wire.objects.insert(xdg_surface, "xdg_surface");
            }
            // xdg_surface.get_toplevel
            ("xdg_surface", 1) => {
                toplevel = request.uint();
                wire.objects.insert(toplevel, "xdg_toplevel");
            }
            // xdg_toplevel.set_title
            ("xdg_toplevel", 2) => {
                print!("\x1b[2J\x1b[H{}", request.text());
            }
            // wl_shm.create_pool
            ("wl_shm", 0) => {
                let id = request.uint();
                wire.objects.insert(id, "wl_shm_pool");
                let file = File::from(wire.files.pop_front().unwrap());
                pools.insert(id, Rc::new(file));
            }
            // wl_shm_pool.create_buffer
            ("wl_shm_pool", 0) => {
                let id = request.uint();
                wire.objects.insert(id, "wl_buffer");
                let buffer = Buffer {
                    file: pools[&object].clone(),
                    offset: request.int(),
                    width: request.int(),
                    height: request.int(),
                    stride: request.int(),
                };
                buffers.insert(id, buffer);
            }
            // wl_shm_pool.destroy, wl_buffer.destroy
            ("wl_shm_pool", 1) | ("wl_buffer", 0) => {
                pools.remove(&object);
                buffers.remove(&object);
                wire.objects.remove(&object);
                // wl_display.delete_id
                wire.send(1, 1, &[Uint(object)]);
            }
```

Remember that the file of `create_pool` isn't in the message. It waits in the queue `files`.

Then the surface, where everything comes together:

```rust title="src/bin/compositor.rs"
            // wl_surface.attach
            ("wl_surface", 1) => attached = Some(request.uint()),
            // wl_surface.frame
            ("wl_surface", 3) => callbacks.push(request.uint()),
            // wl_surface.commit
            ("wl_surface", 6) => {
                if !configured {
                    // xdg_toplevel.configure: any size, no states
                    wire.send(toplevel, 0, &[Int(0), Int(0), Uint(0)]);
                    // xdg_surface.configure
                    wire.send(xdg_surface, 0, &[Uint(1)]);
                    configured = true;
                }
                if let Some(id) = attached.take() {
                    if let Some(buffer) = buffers.get(&id) {
                        show(buffer);
                        // wl_buffer.release
                        wire.send(id, 0, &[]);
                    }
                }
                sleep(Duration::from_millis(16));
                let time = start.elapsed().as_millis() as u32;
                for callback in callbacks.drain(..) {
                    // wl_callback.done
                    wire.send(callback, 0, &[Uint(time)]);
                    // wl_display.delete_id
                    wire.send(1, 1, &[Uint(callback)]);
                }
            }
            _ => {}
        }
    }
}
```

`attach` and `frame` only write something down. `commit` does the work: it answers the first commit with a proposal for the size, shows the picture, gives the buffer back, and sends the callbacks after a short sleep. That sleep is our screen: it "refreshes" about 60 times per second.

A real compositor wouldn't sleep here, because other apps want something too. You will see a better way below.

Last, the drawing. The character `▀` is the upper half of a block. With one color for the letter and one for its background, it is two pixels:

```rust title="src/bin/compositor.rs"
/// Draws with characters: each is two pixels, one above the other.
fn show(buffer: &Buffer) {
    let mut bytes = vec![0; (buffer.stride * buffer.height) as usize];
    let offset = buffer.offset as u64;
    buffer.file.read_exact_at(&mut bytes, offset).unwrap();
    let color = |x: i32, y: i32| {
        let pixel = &bytes[(y * buffer.stride + x * 4) as usize..];
        let (blue, green, red) = (pixel[0], pixel[1], pixel[2]);
        format!("{red};{green};{blue}")
    };
    let step = (buffer.width + 79) / 80;
    let mut text = String::from("\x1b[2H");
    for y in (0..buffer.height - step).step_by(2 * step as usize) {
        for x in (0..buffer.width).step_by(step as usize) {
            let (upper, lower) = (color(x, y), color(x, y + step));
            text += &format!("\x1b[38;2;{upper}m\x1b[48;2;{lower}m▀");
        }
        text += "\x1b[0m\n";
    }
    print!("{text}\x1b[J");
}
```

Start it in a terminal that has at least 80 columns and 35 rows and can show 24-bit colors, such as kitty, iTerm2 or the one in VS Code. On macOS, run `export XDG_RUNTIME_DIR=$TMPDIR` first, in both terminals.

```bash
cargo run --release --bin compositor
```

In a second terminal, start our window:

```bash
WAYLAND_DISPLAY=by-hand cargo run --release --bin window
```

![A terminal that shows the green rings of our window with colored characters](/img/wayland/terminal.webp)

And because it is a protocol, it also works with programs that we didn't write. Try `WAYLAND_DISPLAY=by-hand weston-simple-shm`.

## What real apps need

Now try Firefox. It won't run, because three globals are not enough for it. But which ones does it miss?

To find out, we put a small program between some apps and the compositor of Local Desktop, which removes one global from the list. The apps were Firefox 162, Mousepad (GTK 3), Zenity (GTK 4) and FeatherPad (Qt 6). This is what we saw in December 2026:

| Without this | Firefox | GTK 3 | GTK 4 | Qt 6 |
|---|---|---|---|---|
| `wl_compositor` | crashes | crashes | tries X11 | crashes |
| `wl_shm` | crashes | crashes | tries X11 | crashes |
| `xdg_wm_base` | tries X11 | tries X11 | tries X11 | no window |
| `wl_seat` | crashes | exits | works | works |
| `wl_data_device_manager` | crashes | exits | tries X11 | works |
| `wl_subcompositor` | crashes | works | works | works |
| `wl_output` | works | works | works | works |
| `wp_viewporter` | works | works | works | works |

"Tries X11" means that it gives up on Wayland, and stops if there is no X11 either. "Exits" means that it ends with an error message, and "works" that its window appears. Every app is allowed to expect the core, and the big ones really do.

So the list for a first compositor that runs normal apps is short:

1. `wl_compositor`, `wl_subcompositor`, `wl_shm`
2. `xdg_wm_base`, with windows *and* menus
3. `wl_seat`, `wl_output`
4. `wl_data_device_manager`, at first with answers that do nothing

Then add what makes it pleasant:

| Extension | What people notice without it |
|---|---|
| `fractional-scale`, `viewporter` | Blurred text |
| `xdg-decoration` | Two title bars, or none |
| `cursor-shape` | Mouse pointers in different sizes and styles |
| `text-input` | No input methods, and no useful on-screen keyboard |
| `primary-selection` | The middle mouse button doesn't paste |
| `xdg-activation` | Links open behind the current window |
| `relative-pointer`, `pointer-constraints` | You can't look around in games |
| `linux-dmabuf` | Games and videos are slow |

## Adding a protocol

Our window asks the compositor to draw the title bar, and our compositor doesn't even listen. But it does show the title, in its first line. So let's add `xdg-decoration` and say so.

The steps are the same for every protocol:

1. **Read its file.** Which requests create objects? Which events do you have to send, and when?
2. **Announce it** in the list of globals.
3. **Remember the interface** of every object that it creates.
4. **Wait for the commit** with everything that the file calls double-buffered.
5. **Send the events.**

This file is short. `get_toplevel_decoration` creates an object, and the app waits for its event `configure`, which says who draws the title bar. First the list:

```rust title="src/bin/compositor.rs: instead of the old GLOBALS"
const GLOBALS: [(&str, u32); 4] = [
    ("wl_compositor", 4),
    ("wl_shm", 1),
    ("xdg_wm_base", 1),
    ("zxdg_decoration_manager_v1", 1),
];
```

Then the request, above `_ => {}`:

```rust title="src/bin/compositor.rs: in the match"
            // zxdg_decoration_manager_v1.get_toplevel_decoration
            ("zxdg_decoration_manager_v1", 1) => {
                let id = request.uint();
                wire.objects.insert(id, "zxdg_toplevel_decoration_v1");
                // zxdg_toplevel_decoration_v1.configure: server_side
                wire.send(id, 0, &[Uint(2)]);
            }
```

An app can also say what it would like, with `set_mode`. Our answer is always the same, so we may ignore that.

Restart the compositor. `WAYLAND_DISPLAY=by-hand cargo run --bin globals` prints a fourth line now, and an app that knows this protocol leaves out its own title bar.

With a library you take the same steps. In `wayland-server` for Rust, `create_global` announces it, the trait `GlobalDispatch` answers `bind`, and `Dispatch` answers the requests.

## What a real compositor does

Ours serves one app, believes every number and has no mouse. Here is what you run into when you go on from there, whatever you build.

The examples come from Local Desktop. Its compositor is Rust, too, and lives in `src/android/desktop/`. The part that speaks Wayland, in `server/`, leaves only the messages to the library `wayland-server`. To find your way around, see [Drawing the desktop](/docs/developer/inside/drawing-the-desktop) and [Handling windows and input](/docs/developer/inside/handling-windows-and-input).

### The loop

Our compositor waits for one app. A real one has many, and a screen, and a keyboard. So its heart is a loop that sleeps until something happens, does what is due, and sleeps again:

![The loop: sleep until something happens, read requests and input, send input to the window with focus, draw only if something changed, send frame callbacks once per refresh, flush all events, and sleep again.](/img/wayland/loop.svg)

Three rules keep it honest:

- **Never wait for an app.** An app can hang or be slow. The compositor always works with the last complete picture.
- **Never draw without a reason.** If nobody commits and nothing moves, the loop sleeps, and so does the graphics chip. On a phone, this is battery life.
- **Flush before you sleep.** Events collect in memory. If you forget to send them, the app waits for you while you wait for it.

In Local Desktop: the function `idle` in `mod.rs`.

### Surfaces

Every surface has a pending and a current state, as on the [page about windows](/docs/developer/wayland/showing-a-window#nothing-happens-until-you-commit). The hard part is subsurfaces, whose changes have to wait for the parent.

When a buffer has changed, copy the damaged part to the graphics chip and give the buffer back at once. Then apps get their `release` early, and most of them can live with a single buffer.

In Local Desktop: `server/surface.rs` and `render.rs`.

### Frame pacing

Send the callbacks once per refresh of the screen, and only to surfaces that have asked. If you send them without a clock, for example right after each commit, apps draw as fast as they can. It looks fine, and the fan gets loud.

Hidden windows need less: one callback per second is enough. While the screen is off, send none at all, and all apps stop their animations by themselves.

In Local Desktop: `frame_clock.rs` and `mod.rs`.

### Sizes and places

Send a [proposal for the size](/docs/developer/wayland/behaving-like-a-window) only if something has changed. While the user drags an edge, wait with the next one until the app has answered the last. Otherwise a slow app runs behind hundreds of sizes that nobody wants any more.

Who is on top, where does a new window go, what happens at the edges? Wayland has no opinion about any of that. This is where compositors differ, and where the fun is.

In Local Desktop: `server/toplevel.rs` for the sizes and `windows.rs` for the places.

### Focus

Look for the surface under the pointer from the top window to the bottom one. When it is another one than before, send `leave` to the old one and `enter` to the new one. Two details are easy to miss:

- When a window moves or closes *under* a resting pointer, the pointer is on another surface now. You have to look again, although the mouse didn't move.
- When the keyboard focus changes, the protocol asks for the new selection first and `enter` after it, so that the app can paste right away. But GTK 3 ignores selected text that it is offered before it has the keys. So Local Desktop sends `enter` first.

In Local Desktop: `windows.rs` finds the surface, and `server/seat.rs` sends the events.

### Menus

If a menu doesn't fit, first flip it, then slide it, then make it smaller. A click outside closes all menus from the newest to the oldest.

If menus appear at strange places in your compositor, look at the window geometry first. Apps count from there, and not from the corner of the picture.

In Local Desktop: `server/popup.rs`.

### Apps that break the rules

Every number in every message can be wrong, by mistake or on purpose. A buffer can say that it is bigger than its file, and then reading it would crash the compositor and close every window. So the first rule is: check everything that comes in.

The protocol says which mistakes end the connection. Weston checks nearly all of them, others are more relaxed. Local Desktop doesn't complain, for example, if an app shows a picture before the first `configure`. So test an app with Weston, too: what works on one desktop can be thrown out by a stricter one.

## X11 apps

Some apps still only know X11. **Xwayland** is an X server for them. To the compositor it looks like a Wayland app that has many windows.

There is work left, though. X11 apps expect a window manager, and somebody has to translate between the two worlds: titles, sizes, menus, the clipboard. There are two ways:

1. The compositor does it. It starts Xwayland and is an X11 window manager at the same time. Mutter, KWin and Sway do this, and it is a lot of code.
2. A helper does it. [xwayland-satellite](https://github.com/Supreeeme/xwayland-satellite) runs Xwayland and turns each X11 window into a normal Wayland window. The compositor doesn't have to know anything about X11.

Local Desktop takes the second way, as `session.rs` shows. The helper needs a few globals itself. When we removed them, it stopped right away without `wl_shm`, `wl_subcompositor`, `xdg_wm_base` and `wp_viewporter`, with messages like this one:

```text
Could not bind wp_viewporter: NotPresent
```

It did start without `wl_seat`, `wl_output` and `wl_data_device_manager`. But what is a window worth that you can't click?

## Where to go from here

Our small compositor is a good place to play. From easy to hard:

1. Show the size of the window next to its title.
2. After the first picture, send a second `configure` with 480 x 160, and watch the window follow.
3. Send a `ping` every second, and print a warning when no `pong` comes.
4. Serve two apps at once. `receive` blocks, so you first have to find out which socket has something to read. That is `poll`, which rustix has in its feature `event`.

If you want a real desktop, don't start from the bytes. Take [Smithay](https://smithay.github.io/) for Rust or [wlroots](https://gitlab.freedesktop.org/wlroots/wlroots) for C. They bring the graphics, the input devices and most of the protocols, and each has a small example compositor that you can change step by step. Now you will know what it is doing.
