---
title: Drawing the desktop
description: How Local Desktop turns the pictures of Linux apps, its own shell and its own apps into one frame, and why it draws nothing while nothing changes.
---

Everything on the desktop is painted by one piece of code: the windows of Linux apps, the bar, the dock, the menus and our own apps. That code lives in `src/android/desktop/`, runs on the thread of the [main loop](/docs/developer/inside/starting-up#the-main-loop), and is a Wayland compositor and a desktop at the same time. This page follows a picture from a Linux app to the screen.

If words like surface, commit and buffer are new to you, read [Showing a window](/docs/developer/wayland/showing-a-window) and [Building a compositor](/docs/developer/wayland/building-a-compositor) first.

## One process, one renderer

On most Linux desktops, the panel and the dock are programs of their own that talk to the compositor. Here they would have to run inside PRoot, and start before you see anything. So the compositor draws them itself, with [egui](https://github.com/emilk/egui), a Rust library that describes a user interface again for each frame. egui turns it into triangles, and `render.rs` gives those to OpenGL ES 3.

The window of a Linux app is just one more thing in that description: a rectangle with a texture (a picture in the memory of the GPU). That is why both kinds of windows get the same animations and title bars, and why the dock can look at the list of windows directly.

![Linux apps draw in shared memory, and we upload the damaged areas to textures. The shell and our own apps go through an egui pass that results in shapes. Textures and shapes are painted together, and then Linux apps are told to draw their next frame.](/img/inside/drawing.svg)

## Asleep unless something happens

A desktop that draws 60 times per second while you read a page empties the battery for nothing. So the main loop (`app/event_loop.rs`) sleeps until something wakes it, calls `Desktop::idle`, and goes back to sleep until the moment `idle` returns.

| Wakes it | How |
|---|---|
| A Linux app connected or sent something | `wake_for` registers two file descriptors with Android's `ALooper`: the socket for new apps, and one that stands for all connected apps |
| Input, a new screen size, a lost window | Android's own events |
| Java or another thread has something for the main loop: typed text, the clipboard, a monitor | `send_event` |
| Another thread has something new to show: an icon, the battery, output of the terminal | `ctx.request_repaint()` |
| The screen refreshed | `frame_clock.rs`, but only if somebody asked for that refresh |
| A time has come: the next minute of the clock, a long press, a repeated key | The time that `idle` returned |

`wake_for` registers a descriptor for one wake-up only, and `idle` registers it again when it is done. Otherwise the loop would spin until it gets around to reading the message.

Moving the mouse over a Linux app doesn't need a frame from us either. On the phone's screen, Android draws the mouse pointer, and `cursor.rs` only tells it which picture to use. On an external display we have to paint the pointer ourselves, and each move needs a frame.

## Three amounts of work

Waking up doesn't mean drawing. `Desktop::draw_changes` picks the cheapest thing that is enough. At first, `due` means that egui asked for a pass by now, or that there is input for our own parts:

```rust
let due = due || self.server.stale_layout;
if !due && !self.server.stale_pictures {
    return;
}
// ...
if due {
    self.shell.draw(&mut self.server, &mut self.renderer);
    self.run_commands();
}
self.server.stale_pictures = false;
self.drawn_since_refresh = true;
```

- **Nothing.** An app sent a message that changes nothing you can see.
- **Paint the same shapes again.** An app has a new picture of the same size. The triangles from the last egui pass are still right, only the texture under them has changed. Typing in Firefox or playing a video usually needs nothing more.
- **A full egui pass.** Something of ours changed, or a window was opened, moved, resized or renamed.

The code that notices a change sets the flag: `stale_pictures` for new pixels, `stale_layout` for everything else about windows.

Painting always covers the whole screen. What the app says about the parts that changed (its [damage](/docs/developer/wayland/showing-a-window#say-what-changed)) saves work one step earlier, in the upload.

## From shared memory to a texture

An app draws into a file that it shares with us. When it commits, `server/surface.rs` remembers the buffer and the damage, and `Renderer::upload` copies the damaged areas straight from the mapped file to the texture. A blinking cursor is then a copy of a few pixels, not of the whole window.

- **The buffer goes back at once.** After the copy we don't need it anymore, so the app can draw its next frame in the same memory.
- **More than eight damaged areas become one.** Every area is a call to the driver, and many small calls cost more than one large copy.
- **Red and blue are swapped by the GPU.** Linux apps store blue first. A texture setting (the swizzle) reads the colors in the other order, so no code has to touch the pixels.
- **An app can shrink the file while we have it mapped.** Reading what is gone would kill the whole desktop with a `SIGBUS`, so `Buffer::bytes` asks for the size of the file before each upload. An app that shrinks it during the copy would still get us.
- **A texture keeps its number, even when its size changes.** The shapes only remember that number, and may be painted again without a new egui pass.

## Frame callbacks and the pace of the screen

Apps ask [when to draw the next frame](/docs/developer/wayland/showing-a-window#when-to-draw-the-next-one). We answer once per refresh of the screen, which `FrameClock` learns from Android's `AChoreographer`. It asks for one refresh at a time, and only if we drew something or an app is waiting.

The first change after a refresh is drawn immediately, or typing would feel slow. Whatever comes after it waits for the next refresh (`drawn_since_refresh`), so a busy app can't make us draw more often than the screen can show.

A minimized window, or one below a window that fills the screen, gets only one per second (`HIDDEN_FRAME`). Without any answer, some apps would hang, because they wait for it in the middle of their code. While there is no screen to draw to, nobody gets one. Here the waiting is what we want: apps stop drawing when you leave Local Desktop.

## Waiting for the new size

When you turn the phone, the desktop knows its new size at once, but the apps only have pictures of the old one. If we painted right away, you would see the old page next to an empty area, then a half finished one, and then the right one.

So after a change of the size **nothing is painted until all windows on the screen have drawn at their new size.** `Desktop::resize` asks them for it, and `draw_changes` returns early while `held_until` finds one that isn't ready. Apps still get their frame callbacks, because some draw the new picture only after the next one.

An app that hangs must not freeze the screen, so the patience ends after 400 ms (`PATIENCE` in `server/toplevel.rs`). Then the window is shown as it is. The time counts from the moment when the app fell behind, and further changes don't extend it.

**Android waits as well.** It keeps a picture of the old screen until we have painted our first frame at the new size. [Turning the screen](/docs/developer/inside/starting-up#turning-the-screen) shows how we make it wait. It does so for half a second at most (`LONGEST_FRAME`), a bit longer than our own patience. If you change one of the two times, look at the other: when Android gives up first, it turns the screen while our window still has the old picture.

### When has an app drawn?

Wayland has an answer: the app acknowledges the new size, and its next commit is [drawn for it](/docs/developer/wayland/behaving-like-a-window#who-decides-how-big-a-window-is). Real apps are less strict. Firefox commits its new background first, and the page on top of it later. Xwayland first commits its old picture, stretched to the new size.

So `configure` remembers the topmost surface that filled the window, and the size of its picture in pixels. `has_resized` waits until this very surface fills the window again (a new background below it isn't enough) with a picture of another size (a stretched one has the old size):

```rust
let fills = filled.is_none_or(|(id, before)| {
    let surface = self.surfaces.get(id);
    surface.is_none_or(|it| it.fills(size) && it.pixels != *before)
});
self.acknowledged(client) >= Some(last.serial) && (fills || size == last.size)
```

The last part is for an app that keeps its old size: there is nothing to wait for.

### A single window

The same check helps when you maximize or snap one window. The rest of the desktop goes on, but `Look::update` in `shell/frame.rs` leaves this window's frame and title bar where they are, and `new_pictures` in `server/surface.rs` keeps its half finished pictures away from the GPU. Once the app is ready, the window glides to its new place in one piece. While you drag a window or its edges by hand, nothing is held back, or it would lag behind your finger.

To see all this at work, [record the screen](/docs/developer/inside/handling-windows-and-input#trying-it-out) and look at the frames while you turn it: `adb shell settings put system accelerometer_rotation 0` stops Android from turning it by itself, and `adb shell settings put system user_rotation 1` turns it (`0` turns it back).

## Sharp text at every size

All of our code counts in **points**, as Android does: a button of 36 points looks about the same size on every phone. `Desktop::resize` works out how many pixels a point has. It starts with Android's display density and font size, makes sure that the short side of the screen has room for 480 points, and adds what the user chose in the settings. The result is rounded to quarters, because many apps can't draw sharply at sizes in between.

Apps that support fractional scaling get this number and draw exactly the pixels that we show. The others get the next whole number, draw a picture that is too large, and it is scaled down: a bit soft, but not blocky. See [Sharp on every screen](/docs/developer/wayland/showing-a-window#sharp-on-every-screen).

There is one more way to get blurred text: a sharp picture at half a pixel. That is why everything that places a picture of an app calls `Screen::snap` or `snap_rect`. If text in all apps suddenly looks soft, look for a rectangle that didn't go through them.

## Losing the window, keeping the GPU

When you leave the app, Android takes its window away, and drawing to it would crash. The OpenGL context (which owns all textures) can stay. So `Renderer` has a spare surface of a single pixel. On `suspend`, `show_on(None)` makes it the current one and lets go of the window. On `resume`, `show_on` gets the new window, and the first frame is painted with the textures from before. No app has to draw again, unless the size of the screen changed.

The same function moves the desktop to a monitor or a [wireless display](/docs/developer/inside/using-other-screens) and back.

Sometimes the GPU driver gives up on the context itself. The log then has a line that ends with `0x300e`, and `Renderer::recover` makes a new one. It still has our own pictures, but those of the Linux apps are gone. So `Desktop::draw` tells the apps another scale and then the right one again, because that makes them draw everything anew.

## X11 apps

The compositor has no code for X11. The session starts [xwayland-satellite](https://github.com/Supreeeme/xwayland-satellite), which runs Xwayland and gives every X11 window a normal Wayland window. `desktop/session.rs` starts it again if it crashes, because without it no X11 app opens anymore. If X11 apps are missing, look for `xwayland_satellite` in the [log](/docs/developer/reading-the-logs), under the tag `RustStdoutStderr`.

## Other desktops

If the user chose another desktop in place of our own shell, all of it is a single window that fills the screen (`Server::is_guest`). `desktops.rs` has the script that opens this window:

- **Xfce, MATE and LXQt** know only X11. Xwayland runs without the helper then, and shows its whole screen in one window.
- **KDE Plasma** can run in a window by itself. Its compositor, KWin, draws only with OpenGL, and passes on its picture only as a [dmabuf](/docs/developer/wayland/showing-a-window#pictures-from-the-graphics-chip). It looks for GPUs in `/sys`, which Android hides, so the script tells it where ours is. On phones whose [GPU Linux can't use](#apps-that-use-the-gpu), Mesa draws with the CPU, into [shared memory that looks like a dmabuf](/docs/developer/inside/running-linux-programs#things-androids-kernel-lacks), and we read it like any other.
- **GNOME** has a window only for its developers. A small program, `mutter-devkit`, shows what GNOME sends it through PipeWire, as if it recorded the screen.

Without a GPU, Mesa draws on several threads, and KWin passes on a picture before they are finished. Mesa itself waits then, but only if the buffer can tell when it is done, so PRoot answers that request too. Without it, white stripes stay on the screen.

## Apps that use the GPU

Our compositor uses Android's OpenGL. Linux programs can't: Android's drivers are built for Android's C library. But Android lets apps open `/dev/kgsl-3d0`, the GPU of phones with a Qualcomm chip, and PRoot [translates for it](/docs/developer/inside/running-linux-programs#the-gpu). So Mesa from Arch Linux draws with the GPU, without a change. `has_gpu` in `gpu.rs` decides whether this phone can do it. On all others, Mesa draws with the CPU.

An app hands over its picture as a [dmabuf](/docs/developer/wayland/showing-a-window#pictures-from-the-graphics-chip), often before the GPU has finished it. Waiting on `android_main` would stop the whole desktop. So `unfinished` in `server/surface.rs` asks the buffer, the last picture stays on the screen until it's done, and `wake_for` lets the buffer wake the loop.

Then our GPU reads it where it is, without a copy. Android's driver only takes buffers that Android made, so `share` in `gpu.rs` lets Android make one of the same size, and copies its description with the app's memory in the place of its own. The app gets its buffer back once the GPU has read it (`give_back` in `render.rs`). If Android would arrange the rows differently, as it does for windows between 961 and 1024 pixels wide, the picture is copied to a texture, like one in shared memory.

To see who draws, run this in the terminal of the desktop:

```sh
sudo pacman -S --needed mesa-utils
eglinfo -B -p wayland | grep renderer
```

`FD740` is an Adreno 740, `llvmpipe` is the CPU. `LIBGL_ALWAYS_SOFTWARE=1` in front of a command starts an app without the GPU. Emulators have none that works here, so test on a phone.

## Measuring it

An idle desktop should show no frames, except a few when the minute changes on the clock. Ask Android how many there were:

```sh
adb shell dumpsys SurfaceFlinger --timestats -clear -enable
sleep 10    # leave the desktop alone, or do what you want to measure
adb shell dumpsys SurfaceFlinger --timestats -dump | grep -A3 'layerName = .*localdesktop'
adb shell dumpsys SurfaceFlinger --timestats -disable
```

`totalFrames` is the number to look at, and no output means no frames. For the CPU, `adb shell top -H -p $(adb shell pidof io.github.localdesktop)` lists the threads of the app. Use a release build, and measure the old and the new build in turns: the numbers of an emulator change with everything else your computer does.

If the desktop never comes to rest, print `ctx.repaint_causes()` in `Shell::draw`. It names the lines of code that asked for the frame.

## Traps

- **Never repaint continuously.** Call `request_repaint()` only while something is really moving, and `request_repaint_after` for something like a clock. One forgotten call draws all day.
- **From another thread, only `request_repaint()` works.** A request with a delay doesn't wake the loop, see the callback in `Shell::new`.
- **Don't touch `ctx` inside `ctx.memory_mut`, `data_mut` or `input`.** egui holds a lock during these closures, and `ctx.request_repaint()` wants the same one. The app freezes. In a debug build it panics after ten seconds. `Shell::order` shows the way: collect inside, act outside.
- **Set the right flag.** If a window only updates after you open a menu, some code changed it without `stale_layout`. If it shows an old picture, look at `stale_pictures`.
- **Don't free textures too early.** A closed window still fades out with its last picture, so textures wait in `dropped_pictures`.

## Where to look

| File in `src/android/desktop/` | What |
|---|---|
| `mod.rs` | `idle`, `draw`, `frame_done`, `resize`, `held_until` |
| `frame_clock.rs` | The pace of the screen |
| `render.rs` | OpenGL: windows, uploads, painting |
| `gpu.rs` | What GPU the phone has, and how ours reads what Linux drew |
| `server/surface.rs`, `server/output.rs` | Buffers, damage and commits, scale and rounding |
| `server/toplevel.rs` | Which size a window was asked for, and whether it has drawn at it |
| `shell/mod.rs`, `shell/frame.rs`, `shell/ground.rs` | The egui pass, the windows, the background |
| `cursor.rs` | The mouse pointer |

The shell on top of all this is described in [Building the shell](/docs/developer/inside/building-the-shell), and what happens with your clicks in [Handling windows and input](/docs/developer/inside/handling-windows-and-input).
