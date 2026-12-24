---
title: Behaving like a window
description: How a Wayland compositor and an app agree on the size of a window, why configure and ack_configure exist, and how states, title bars, menus and positioners work.
---

## Who decides how big a window is?

Neither side alone. The compositor knows the screen and what the user drags. The app knows how small its content can get. So the compositor proposes, and the app answers.

![The first size of a new window](/img/wayland/configure.svg)

- **A commit without a picture** asks "how big should I be?". Showing one before `ack_configure` is an error, and the compositor hangs up.
- **`xdg_toplevel.configure`** brings the size and the states. 0 means "as you like".
- **`xdg_surface.configure`** says that the proposal is complete, and gives it a number, a **serial**. The app sends it back with `ack_configure`.

Why the serial? Because messages pass each other on the way. Here our window is maximized, and the user makes it small again. The compositor printed this, so the arrows are what it sends:

<Talk left="the compositor" right="our window">

```text
 -> xdg_toplevel#9.configure(480, 320, array[4])
 -> xdg_surface#8.configure(11)
```

The proposal 11: 480 x 320 units, and one state, "activated".

```text
wl_shm#5.create_pool(new id wl_shm_pool#14, fd 28, 3553280)
wl_shm_pool#14.create_buffer(new id wl_buffer#17, 0, 1280, 694, 5120, 1)
wl_shm_pool#14.destroy()
 -> wl_display#1.delete_id(14)
wl_surface#7.attach(wl_buffer#17, 0, 0)
wl_surface#7.damage_buffer(0, 0, 1280, 694)
wl_surface#7.frame(new id wl_callback#18)
wl_surface#7.commit()
 -> wl_buffer#15.release()
```

Not the answer: the app was still drawing this picture in the old size. Without a serial, the compositor would move the window now, and you would see it jump.

```text
xdg_surface#8.ack_configure(11)
wl_buffer#15.destroy()
 -> wl_display#1.delete_id(15)
 -> wl_callback#18.done(972232)
 -> wl_display#1.delete_id(18)
```

The app has seen the proposal. The next commit is the answer.

```text
wl_shm#5.create_pool(new id wl_shm_pool#14, fd 34, 614400)
wl_shm_pool#14.create_buffer(new id wl_buffer#15, 0, 480, 320, 1920, 1)
wl_shm_pool#14.destroy()
 -> wl_display#1.delete_id(14)
wl_surface#7.attach(wl_buffer#15, 0, 0)
wl_surface#7.damage_buffer(0, 0, 480, 320)
wl_surface#7.frame(new id wl_callback#16)
wl_surface#7.commit()
```

The window changes its size and its place in one step.

</Talk>

This is what Wayland is proud of: **every frame is perfect**. You never see a window that is half resized.

If you drag an edge, proposals come faster than most apps can draw. An app may skip all but the newest, and only answers that one.

Our window already sends `ack_configure`. It only has to use the size. Add this arm to the `match`, above `_ => {}`:

```rust title="src/bin/window.rs: in the match"
            // xdg_toplevel.configure
            ("xdg_toplevel", 0) => {
                let (width, height) = (event.int(), event.int());
                if width != 0 {
                    picture.size.0 = width;
                }
                if height != 0 {
                    picture.size.1 = height;
                }
            }
```

The next frame callback draws in the new size, and that commit is the answer.

## States

The array in `xdg_toplevel.configure` lists what the window is at the moment:

| State | What the app does with it |
|---|---|
| `maximized` | Fills exactly the given size, without rounded corners and shadows |
| `fullscreen` | The same, but it may stay smaller. Then the compositor fills the rest, for example with black |
| `tiled_left` and three more | Leaves out the shadow on that side |
| `resizing` | Never gets bigger than the given size, but may stay a little smaller, as terminals do |
| `activated` | Draws itself as the active window |
| `suspended` | Nobody can see it, so it can stop its animations |

An app can ask for some of them, for example with `set_maximized`. It is only a wish: the states in the next `configure` say if the compositor agreed. Only `set_minimized` gets no answer. The app never finds out that it is minimized.

## Being closed, and being alive

`close` means that the user pressed the close button. It is a question, so an editor can still ask about unsaved text.

`ping` checks if the app is still there. The app sends its serial back with `pong`. If it doesn't, the desktop says that the app is "not responding", and offers to end it.

```rust title="src/bin/window.rs: in the match"
            // xdg_toplevel.close
            ("xdg_toplevel", 1) => break,
            // xdg_wm_base.ping
            ("xdg_wm_base", 0) => {
                // xdg_wm_base.pong
                wire.send(wm_base, 3, &[Uint(event.uint())]);
            }
```

## Who draws the title bar?

From the start it was the app, as part of its own picture: **client-side decoration**. GNOME apps use this to put buttons and tabs into the title bar.

A shadow makes the picture bigger than the window. So the app tells which part counts as the window. This is Zenity, whose shadow is 22 units wide:

```text
 -> xdg_surface#37.set_window_geometry(22, 22, 300, 249)
 -> wp_viewport#33.set_destination(344, 293)
```

KDE and others prefer that all title bars look the same, so there the compositor draws them: **server-side decoration**. An app asks for it with the extension `xdg-decoration`. This goes into `main`, above the line with `wl_surface.commit`:

```rust title="src/bin/window.rs: above the first commit"
    let manager = wire.bind("zxdg_decoration_manager_v1", 1);
    if let Some(manager) = manager {
        let decoration = wire.create("zxdg_toplevel_decoration_v1");
        // zxdg_decoration_manager_v1.get_toplevel_decoration
        wire.send(manager, 1, &[Uint(decoration), Uint(toplevel)]);
        // zxdg_toplevel_decoration_v1.set_mode: server_side
        wire.send(decoration, 1, &[Uint(2)]);
    }
```

Note the `if let`. GNOME's compositor doesn't have this extension, and an app has to work without it. It then draws a title bar itself, or lives without one, like ours.

Run it again. Maximize the window, drag an edge, close it: the rings always fill it. Without a title bar, use the keys of your desktop. On GNOME, Super+Up maximizes a window and Alt+F4 closes it.

## Moving a window

An app can't move its window, because it doesn't know where it is. It can only say "the user is dragging me", with `xdg_toplevel.move`. That needs a mouse, so it is on the [next page](/docs/developer/wayland/handling-input#serials-proof-that-the-user-did-something).

## Menus

A menu is a surface of its own, because it often sticks out of the window. Its role is `xdg_popup`, and it always has a parent.

It belongs below its button. But if there is no room, the app doesn't know, as it doesn't know where its window is. So it describes the place with rules, in an `xdg_positioner`, and the compositor does the arithmetic.

<Place>

![Where the compositor puts a menu](/img/wayland/positioner.svg)

</Place>

Here the editor Mousepad opens its File menu:

```text
 -> xdg_wm_base#23.create_positioner(new id xdg_positioner#35)
 -> xdg_positioner#35.set_size(285, 355)
 -> xdg_positioner#35.set_anchor_rect(0, 0, 37, 25)
 -> xdg_positioner#35.set_offset(0, 0)
 -> xdg_positioner#35.set_anchor(6)
 -> xdg_positioner#35.set_gravity(8)
 -> xdg_positioner#35.set_constraint_adjustment(59)
 -> xdg_wm_base#23.get_xdg_surface(new id xdg_surface#38, wl_surface#36)
 -> xdg_surface#38.get_popup(new id xdg_popup#39, xdg_surface#29, xdg_positioner#35)
 -> xdg_positioner#35.destroy()
 -> xdg_popup#39.grab(wl_seat#18, 18)
 -> wl_surface#36.commit()
xdg_popup#39.configure(0, 25, 285, 355)
```

- **Size:** 285 x 355 units.
- **Anchor rectangle:** the button "File", in the corner of the window.
- **Anchor** 6 is `bottom_left`: the menu is attached to that corner of the button.
- **Gravity** 8 is `bottom_right`: from there it grows down and to the right.
- **Adjustment** 59 is 1 + 2 + 8 + 16 + 32. If the menu doesn't fit, the compositor may flip it to the other side of the button, then slide it in both directions, and as a last resort make it smaller.

The last line is the result: 0 to the right and 25 down, exactly below the button. From here on, a menu works like a window: `xdg_surface.configure`, `ack_configure`, the first picture.

`grab` makes it a real menu. `wl_seat#18` is the user's mouse and keyboard, and the second 18 is the serial of the click. The compositor now sends all keys to the menu, and closes it when the user clicks somewhere else. Then the app gets `xdg_popup.popup_done`. A tooltip has no grab, because it shouldn't take the keyboard.

A menu can open another menu, whose parent is the first one. They have to be closed in the opposite order, the newest first, or the compositor hangs up.
