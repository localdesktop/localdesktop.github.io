---
title: Showing a window
description: Surfaces, commits, shared memory buffers, damage, frame callbacks and scaling in Wayland, and a window in Rust that does it all without a library.
---

## A surface, and two more objects

A **surface** (`wl_surface`) is a rectangle that can show pixels. It is the heart of Wayland: windows, menus, mouse pointers and the picture you drag along are all surfaces.

What a surface is used for is its **role**. To be a window, it needs two more objects, from the extension `xdg-shell`:

![Which object creates which](/img/wayland/objects.svg)

- `wl_surface` has the pixels.
- `xdg_surface` has what windows and menus have in common.
- `xdg_toplevel` is a window, with a title and a close button.

This is the start of `src/bin/window.rs`. It compiles when you have the whole page:

```rust title="src/bin/window.rs"
use std::{
    env,
    fs::{self, File},
    io::Write,
    os::fd::AsFd,
};

use by_hand::{Arg::*, Wire};

struct Picture {
    size: (i32, i32),
    center: (f32, f32),
    time: u32,
}

fn main() {
    let mut wire = Wire::connect();
    let compositor = wire.bind("wl_compositor", 4).unwrap();
    let shm = wire.bind("wl_shm", 1).unwrap();
    let wm_base = wire.bind("xdg_wm_base", 1).unwrap();

    let surface = wire.create("wl_surface");
    // wl_compositor.create_surface
    wire.send(compositor, 0, &[Uint(surface)]);
    let xdg_surface = wire.create("xdg_surface");
    // xdg_wm_base.get_xdg_surface
    wire.send(wm_base, 2, &[Uint(xdg_surface), Uint(surface)]);
    let toplevel = wire.create("xdg_toplevel");
    // xdg_surface.get_toplevel
    wire.send(xdg_surface, 1, &[Uint(toplevel)]);
    // xdg_toplevel.set_title
    wire.send(toplevel, 2, &[Text("Made by hand")]);
    // wl_surface.commit
    wire.send(surface, 6, &[]);
```

We bind `wl_compositor` in version 4, because `damage_buffer` came with it.

The commit has no picture yet. It asks the compositor how big the window should be, and the [next page](/docs/developer/wayland/behaving-like-a-window) is about its answer.

## Nothing happens until you commit

When you resize a window, the picture, its size and the area that changed have to change together. If the compositor drew the screen in the middle of that, you would see half of it.

So requests to a surface are only notes. They collect in the **pending** state. `wl_surface.commit` turns all of them into the **current** state, in one step.

![A commit makes all changes current at once](/img/wayland/commit.svg)

The descriptions call this "double-buffered". Forgetting the commit is the most common mistake in Wayland: nothing happens, and nothing complains.

## A picture is a file

The simplest way to pass pixels is `wl_shm`, shared memory:

1. Create a file without a name, and write the pixels into it.
2. Pass it to the compositor. This gives a **pool**.
3. Say which part of the pool is a picture. This gives a **buffer**.

The **stride** of a buffer is the number of bytes from one line to the next, because some programs leave a gap at the end of each line. Our format is `xrgb8888`: four bytes per pixel, which lie in memory as blue, green, red, and one that is not used.

This goes to the very end of the file. It draws green rings that move outwards:

```rust title="src/bin/window.rs: at the end"
fn draw(wire: &mut Wire, shm: u32, surface: u32, picture: &Picture) {
    let (width, height) = picture.size;
    let (center_x, center_y) = picture.center;
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let (x, y) = (x as f32 - center_x, y as f32 - center_y);
            let distance = x.hypot(y);
            let phase = distance / 9.0 - picture.time as f32 / 200.0;
            let wave = (phase.sin() + 1.0) / 2.0;
            let light = wave * (-distance / 160.0).exp();
            let mix = |a: f32, b: f32| (a + (b - a) * light) as u8;
            let blue = mix(26.0, 108.0);
            let green = mix(32.0, 224.0);
            let red = mix(20.0, 85.0);
            pixels.extend([blue, green, red, 0]);
        }
    }

    let path = env::temp_dir().join("made-by-hand");
    let mut options = File::options();
    options.read(true).write(true).create(true).truncate(true);
    let mut file = options.open(&path).unwrap();
    fs::remove_file(path).unwrap();
    file.write_all(&pixels).unwrap();

    let pool = wire.create("wl_shm_pool");
    let size = pixels.len() as i32;
    // wl_shm.create_pool
    wire.send(shm, 0, &[Uint(pool), Fd(file.as_fd()), Int(size)]);
    let buffer = wire.create("wl_buffer");
    let xrgb8888 = 1;
    let args = [
        Uint(buffer),
        Int(0), // Where it starts in the pool.
        Int(width),
        Int(height),
        Int(width * 4),
        Uint(xrgb8888),
    ];
    // wl_shm_pool.create_buffer
    wire.send(pool, 0, &args);
    // wl_shm_pool.destroy
    wire.send(pool, 1, &[]);

    // wl_surface.attach
    wire.send(surface, 1, &[Uint(buffer), Int(0), Int(0)]);
    let everything = [Int(0), Int(0), Int(width), Int(height)];
    // wl_surface.damage_buffer
    wire.send(surface, 9, &everything);
    let callback = wire.create("wl_callback");
    // wl_surface.frame
    wire.send(surface, 3, &[Uint(callback)]);
    // wl_surface.commit
    wire.send(surface, 6, &[]);
}
```

Most apps use `memfd_create`, which makes a file that only exists in memory, and map it. We write to a normal file and delete its name, because that also works on macOS and needs no `unsafe`.

## Whose memory is it?

Both programs see the same memory. After the commit, **the buffer belongs to the compositor**, which may read it at any time. If you draw into it now, people see half of the old picture and half of the new one.

The event `wl_buffer.release` gives it back. Real apps take turns with two or three buffers. Ours makes a new one for each picture, which is slower, but simpler to follow.

## Say what changed

`damage_buffer` names the part of the picture that is new. The compositor often copies the pixels to the graphics chip, and this way it copies only that part. A blinking cursor changes 40 pixels, not two million. If you forget the damage, the compositor may keep showing the old picture.

The older request `damage` counts in units of the surface instead of pixels of the buffer. That matters as soon as the window is [scaled](#sharp-on-every-screen).

## When to draw the next one

With a timer, an app might draw 60 times per second while the screen refreshes 120 times, or while the window is hidden. So it asks instead: `wl_surface.frame` creates a callback, and its event `done` means that now is a good time to draw.

![One picture per refresh](/img/wayland/frames.svg)

While the window is hidden, `done` comes rarely or not at all, and the app sleeps. So nothing but drawing should ever wait for a frame callback.

The rest of `main` is a loop over events. It goes above `draw`, right after the first block:

```rust title="src/bin/window.rs"
    let mut picture = Picture {
        size: (480, 320),
        center: (240.0, 160.0),
        time: 0,
    };
    let mut shown = false;
    while let Some(mut event) = wire.receive() {
        match (event.interface, event.opcode) {
            // wl_display.error
            ("wl_display", 0) => {
                let (object, code) = (event.uint(), event.uint());
                let text = event.text();
                panic!("Object {object}, error {code}: {text}");
            }
            // wl_display.delete_id
            ("wl_display", 1) => {
                wire.objects.remove(&event.uint());
            }
            // xdg_surface.configure
            ("xdg_surface", 0) => {
                // xdg_surface.ack_configure
                wire.send(xdg_surface, 4, &[Uint(event.uint())]);
                if !shown {
                    draw(&mut wire, shm, surface, &picture);
                    shown = true;
                }
            }
            // wl_callback.done
            ("wl_callback", 0) => {
                picture.time = event.uint();
                draw(&mut wire, shm, surface, &picture);
            }
            // wl_buffer.release
            ("wl_buffer", 0) => {
                // wl_buffer.destroy
                wire.send(event.object, 0, &[]);
            }
            _ => {}
        }
    }
}
```

Without the arm for `wl_display.error`, a mistake looks like a window that vanishes for no reason.

Run `cargo run --bin window`, and stop it with Ctrl+C:

![Our window on Local Desktop](/img/wayland/window.webp)

If yours has no title bar, the compositor expects [the app to draw it](/docs/developer/wayland/behaving-like-a-window#who-draws-the-title-bar).

This is one of its pictures, printed by a compositor with `WAYLAND_DEBUG=server`. The arrows are what the compositor sends.

<Talk left="the compositor" right="our window">

```text
wl_shm#5.create_pool(new id wl_shm_pool#14, fd 28, 614400)
wl_shm_pool#14.create_buffer(new id wl_buffer#15, 0, 480, 320, 1920, 1)
wl_shm_pool#14.destroy()
 -> wl_display#1.delete_id(14)
```

614400 bytes are 480 x 320 pixels of 4 bytes. The pool may go, the buffer keeps the memory.

```text
wl_surface#7.attach(wl_buffer#15, 0, 0)
wl_surface#7.damage_buffer(0, 0, 480, 320)
wl_surface#7.frame(new id wl_callback#19)
wl_surface#7.commit()
```

Until the last line, nothing has changed on the screen.

```text
 -> wl_buffer#17.release()
wl_buffer#17.destroy()
 -> wl_display#1.delete_id(17)
```

The picture before this one comes back, and we destroy it.

```text
 -> wl_callback#19.done(962309)
 -> wl_display#1.delete_id(19)
```

Time for the next one. The number is a time in milliseconds, which moves the rings.

</Talk>

## Sharp on every screen

A phone has as many pixels as a big monitor. If one unit of the window were one pixel, you couldn't read any text there. So everything has two sizes:

- **Buffer size**: the pixels in the picture.
- **Surface size**: what the user sees, in units that are about equally big on every screen. The mouse uses them too.

The first solution was a whole number. `wl_surface.set_buffer_scale(2)` says that 2 x 2 pixels are one unit. That is too coarse: many laptops need 1.5.

Today the compositor sends the scale it would like, with `fractional-scale`. The app brings a bigger picture, and says with `viewporter` how big it should appear. This is Zenity, a GTK 4 program, at a scale of 1.5:

```text
wp_fractional_scale_v1#32.preferred_scale(180)
 -> wl_shm_pool#44.create_buffer(new id wl_buffer#45, 0, 516, 440, 2064, 0)
 -> wp_viewport#33.set_destination(344, 293)
```

The protocol counts in steps of 1/120, so 180 means 1.5. The window is 344 x 293 units big, and its picture 516 x 440 pixels.

Our window ignores all of this. The compositor enlarges it, and it looks a little soft.

## Surfaces inside surfaces

In a video player, the video changes 60 times per second, the buttons around it almost never. With a **subsurface** (`wl_subsurface`), the video gets a surface of its own inside the window, and the app doesn't have to mix it into its picture.

By default the changes of a subsurface wait until the parent commits, so that both change together. A video turns this "synchronized" mode off.

## Pictures from the graphics chip

A picture of 1920 x 1200 pixels has 9 MB. At 60 per second, that is more than 500 MB to copy every second. But games and browsers draw on the graphics chip, so their picture is already where the compositor needs it.

A **dmabuf** is a file descriptor for such memory. The extension `linux-dmabuf` turns it into a normal `wl_buffer`, and everything on this page stays the same. The compositor first says which formats it can read, because graphics chips store pixels in many strange orders. With OpenGL or Vulkan, the driver does all of this for you.

The chip may still be drawing when the commit arrives, and the compositor has to wait for it. There are two ways to know for how long:

- **Implicit**: the driver attaches the information to the memory, and everybody who uses it waits without knowing.
- **Explicit**: with each commit the app names two marks on a counter. The graphics chip reaches the first when the picture is finished. The compositor sets the second when it no longer needs the memory. This is the extension `linux-drm-syncobj`.
