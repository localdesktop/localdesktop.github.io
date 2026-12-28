---
title: Drawing the desktop
description: How the windows of Linux apps, our shell and our own apps become one frame, why nothing is drawn while nothing changes, and how to measure it.
---

Compositor, shell and our own apps run on one thread, in `src/android/desktop/`. For surfaces, buffers and commits, see [Showing a window](/docs/developer/wayland/showing-a-window).

![From apps and the shell to one frame](/img/inside/drawing.svg)

## One renderer

[egui](https://github.com/emilk/egui) describes everything as triangles, and `render.rs` paints them with OpenGL ES 3. The window of a Linux app is a rectangle with a texture. So all windows get the same title bars and animations.

- **Buffers in shared memory** go back to the app right after the upload.
- **More than eight damaged areas become one**, because each is a call to the driver.
- **An app can shrink its buffer while we read it**, which would end the desktop with `SIGBUS`. `Buffer::bytes` checks the size before each upload.

## Asleep unless something happens

The loop calls `Desktop::idle`, and sleeps until the time that it returns, or until something wakes it:

| Wakes it | How |
|---|---|
| A Linux app connects or sends something | `wake_for`, which has to be called again after each time |
| Input, a new size, a lost window | Android |
| Text, the clipboard, a monitor | `send_event` |
| An icon, the battery, output of the terminal | `ctx.request_repaint()` |
| The screen refreshes | `frame_clock.rs`, only if we asked |

Then `draw_changes` does as little as it can:

| What changed | Said with | Work |
|---|---|---|
| Nothing you can see | none | None |
| The picture in a window | `mark_stale` | Paint the same triangles again, on its screen |
| A window or something of ours | `stale_layout`, `request_repaint` | A pass of egui, then paint all screens |

The first change after a refresh is drawn at once, all others wait for the next one. Apps may draw once per refresh, those you can't see once per second (`HIDDEN_FRAME`), and none while the desktop is in the background.

## Waiting for the new size

After the screen turned, **nothing is painted until all visible windows have drawn at their new size**, for 400 ms at most (`PATIENCE`). [Android waits for us](/docs/developer/inside/starting-up#turning-the-screen) a bit longer, 500 ms. If you change one of the two, look at the other.

A new commit isn't enough. Firefox first sends its background, Xwayland the old picture, stretched. So `has_resized` waits until the same surface fills the window again, with a picture of another size.

A single window that is maximized waits the same way, while the rest of the desktop goes on.

## Sharp text at every size

`Desktop::resize` computes how many pixels a point has: Android's density times its font size, at least 480 points for the short side, plus the user's choice, rounded to quarters.

If the text of all apps looks soft, something places their pictures between two pixels. Send its rectangle through `Screen::snap_rect`.

## Apps that use the GPU

On phones with an Adreno 6xx or newer, Mesa draws with the GPU, and [PRoot translates](/docs/developer/inside/running-linux-programs#the-gpu). `has_gpu` in `gpu.rs` decides. On all others, Mesa draws with the CPU.

The picture comes as a dmabuf, often before the GPU has finished it. Then the last one stays on the screen, and the buffer wakes the loop: `poll` on it says when the GPU is done, [the implicit way](/docs/developer/wayland/showing-a-window#pictures-from-the-graphics-chip). There is no `linux-drm-syncobj`. `share` in `gpu.rs` lets our GPU read it without a copy, if Android would arrange its rows the same way.

[This command](/docs/user/using-the-hardware#gpu) tells who draws.

## X11 apps

[xwayland-satellite](https://github.com/Supreeeme/xwayland-satellite) gives every X11 window a Wayland window. `session.rs` starts it again when it ends. If no X11 app opens, look for `xwayland_satellite` in [the log](/docs/developer/reading-the-logs#what-the-tags-mean). It stops if our compositor lacks `wl_shm`, `wl_subcompositor`, `xdg_wm_base` or `wp_viewporter`.

- **The scale of one window becomes that of all X11 apps.** So windows drawn smaller, because they don't fit, still get the scale of the screen.
- **A new window as large as the screen comes as a full-screen one.** If it wants a title bar, it is maximized instead.

![FilmCraft, an X11 app, in a window](/img/x11-window.webp#boxed)

### Other desktops

`Server::is_guest` is true, and the script is in `desktops.rs`:

| Desktop | How |
|---|---|
| Xfce, MATE, LXQt | Xwayland shows its whole screen in the window |
| KDE Plasma | KWin runs in the window. It only takes dmabufs, so without a GPU it gets [a stand-in](/docs/developer/inside/running-linux-programs#what-android-lacks) |
| GNOME | `gnome-shell --devkit` opens a viewer for its screen |

## Measuring it

A desktop at rest draws only when the clock changes. This counts the frames:

```sh
adb shell dumpsys SurfaceFlinger --timestats -clear -enable
sleep 10
adb shell dumpsys SurfaceFlinger --timestats -dump | grep -A3 'layerName = .*localdesktop'
adb shell dumpsys SurfaceFlinger --timestats -disable
```

`totalFrames` is the number, and no output means none. For the CPU, thread by thread:

```sh
adb shell top -H -p $(adb shell pidof io.github.localdesktop)
```

Use a release build on a phone. If the desktop never rests, print `ctx.repaint_causes()` in `Shell::draw`: it names the lines that asked for a frame.

## Traps

- **Only ask for a repaint while something moves.** One forgotten `request_repaint()` draws all day.
- **From another thread, `request_repaint_after` doesn't wake the loop.** Only `request_repaint()` does.
- **Don't touch `ctx` inside of `ctx.memory_mut`, `data_mut` or `input`.** egui holds a lock there, and the app freezes. Collect inside, act outside, like `Shell::order`.
- **A window that changes only after you open a menu** needs `stale_layout`.
- **Put the textures of a closed window into `dropped_pictures`.** It still fades out with them.

## Where to look

| File in `src/android/desktop/` | What |
|---|---|
| `mod.rs` | `idle`, `draw`, `resize`, `held_until` |
| `render.rs`, `gpu.rs`, `frame_clock.rs` | OpenGL, buffers of the GPU, the pace of the screen |
| `server/surface.rs`, `server/output.rs` | Damage and commits, scale and rounding |
| `server/toplevel.rs` | Which size a window has to have, and whether it drew at it |
| `shell/mod.rs`, `shell/frame.rs` | The pass of egui, the windows |
