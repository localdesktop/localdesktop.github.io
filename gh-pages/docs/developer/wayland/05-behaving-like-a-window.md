---
title: Behaving like a window
description: How a Wayland compositor and an app agree on the size of a window, why configure and ack_configure exist, and how states, title bars, menus and positioners work.
---

After this page your window can be resized, maximized and closed, and you know how a menu finds its place without knowing where it is.

## Who decides how big a window is?

Neither side alone. The compositor knows the screen and what the user drags. The app knows how small its content can get. So the compositor proposes, and the app answers.

It takes one message more than you would expect. This is the whole conversation:

![A new window: commit without a picture, then configure from the compositor, then ack_configure and a commit with a picture. Later the user maximizes the window: configure with the new size, a commit that is still in the old size, then ack_configure and a commit in the new size. Only then does the window move.](/img/wayland/configure.svg)

**The first time**, the app commits without a picture, which asks "how big should I be?". Two events come back. `xdg_toplevel.configure` brings the size and the states. `xdg_surface.configure` says that the proposal is complete, and gives it a number. Such a number on an event is called a **serial**. A width or height of 0 means "as you like".

The app sends the serial back with `ack_configure`, and commits its first picture. Showing a picture before that is an error, and the compositor hangs up.

**Later**, you maximize the window. Look at the third arrow in the lower half of the picture. The app was animating, and had already sent a frame in the old size before it saw the proposal. The two messages passed each other on the way.

If there were no `ack_configure`, the compositor couldn't tell this old frame from the answer. It would move the window to the corner while it is still small, and you would see it jump. With the serial, it knows exactly which commit is the answer. Until then it keeps showing the old picture in the old place.

This is what Wayland is proud of: **every frame is perfect**. You never see a window that is half resized. The price is this little dance.

If you drag the edge of a window, proposals come faster than most apps can draw. That is fine. An app may skip all but the newest, and only answers that one.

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

The next frame callback draws a picture in the new size, and that commit is the answer.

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

An app can ask for some of them, for example with `set_maximized` or `set_fullscreen`. It is only a wish. The compositor always answers with a `configure`, and the states in it say if it agreed. Only `set_minimized` gets no answer: the app never finds out that it is minimized.

## Being closed, and being alive

There are two events that every window has to handle. `close` means that the user pressed the close button. It is a question, so an editor can still ask about unsaved text.

`ping` checks if the app is still there. It has a serial too, which the app sends back with `pong`. If no `pong` comes, the desktop says that the app is "not responding", and offers to end it.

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

In Wayland it was the app from the start, which is called **client-side decoration**. The app draws title, buttons and shadow as part of its own picture. GNOME apps use this to put buttons and tabs into the title bar.

A shadow makes the picture bigger than the window. So the app tells which part counts as the window. This is Zenity again, whose shadow is 22 units wide:

```text
 -> xdg_surface#37.set_window_geometry(22, 22, 300, 249)
 -> wp_viewport#33.set_destination(344, 293)
```

KDE and others prefer that all title bars look the same, so there the compositor draws them. That is **server-side decoration**. An app can ask for it with the extension `xdg-decoration`. Put this into `main`, above the line with `wl_surface.commit`:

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

Note the `if let`. GNOME's compositor doesn't have this extension, and an app has to work without it. It then draws a title bar itself, or lives without one, like our window.

Run it again. Maximize the window, drag an edge, close it: the rings always fill it. If it has no title bar, use the keys of your desktop. On GNOME, Super+Up maximizes a window and Alt+F4 closes it.

## Moving a window

An app can't move its window, because it doesn't know where it is. What it can say is "the user is dragging me", with `xdg_toplevel.move`. The compositor does the rest. We will build this on [the next page](/docs/developer/wayland/handling-input), because it needs the mouse.

## Menus

A menu is a surface of its own, because it often has to stick out of the window. Its role is `xdg_popup`, and it always has a parent.

Where should it go? Below the button, of course. But what if there is no room below? The app doesn't know, as it doesn't know where its window is. So it describes the place with rules, and the compositor does the arithmetic. The rules are in an `xdg_positioner`.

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

Read it with the protocol file next to you:

- The menu is 285 x 355 units big.
- The **anchor rectangle** is the button "File", in the corner of the window, 37 x 25 units big.
- **Anchor** 6 is `bottom_left`: that corner of the button is where the menu is attached.
- **Gravity** 8 is `bottom_right`: from there it grows down and to the right.
- The **adjustment** 59 is 1 + 2 + 8 + 16 + 32. If the menu doesn't fit, the compositor may slide it in both directions, flip it to the other side of the button, and as a last resort make it smaller.

The answer in the last line is the result: 0 to the right and 25 down, exactly below the button. From here on a menu works like a window: `xdg_surface.configure` follows, the app sends `ack_configure`, and then its first picture.

![On the left the menu fits and hangs below the button. On the right there is no room below, so the compositor flips it to above the button.](/img/wayland/positioner.svg)

The line with `grab` makes it a real menu. In it, `wl_seat#18` is the user's mouse and keyboard, and the second 18 is the serial of the click. The [next page](/docs/developer/wayland/handling-input) explains both. `grab` asks the compositor to send all keys to the menu, and to close it when the user clicks somewhere else. When that happens, the app gets `xdg_popup.popup_done`. A tooltip has no grab, because it shouldn't take the keyboard.

A menu can open another menu, whose parent is the first one. They have to be closed in the opposite order, the newest first, or the compositor hangs up.
