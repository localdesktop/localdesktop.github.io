---
title: Handling input
description: Seats, focus, pointer, keyboard and touch events in Wayland, what a keymap is and why it arrives as a file, what serials are for, and how a window is moved and gets its mouse pointer.
---

## The seat

A **seat** (`wl_seat`) is a person in front of the computer: one pointer, one keyboard, perhaps a touchscreen. Three mice still move one pointer, so an app sees one.

The seat first says what it has, in one number: 1 for a pointer, 2 for a keyboard, 4 for a touchscreen. When a device comes or goes, it says the whole list again. So this arm creates an object only for what wasn't there before:

```rust title="src/bin/window.rs: in the match"
            // wl_seat.capabilities
            ("wl_seat", 0) => {
                let now = event.uint();
                let new = now & !devices;
                devices = now;
                if new & 1 != 0 {
                    let pointer = wire.create("wl_pointer");
                    // wl_seat.get_pointer
                    wire.send(event.object, 0, &[Uint(pointer)]);
                }
                if new & 2 != 0 {
                    let keyboard = wire.create("wl_keyboard");
                    // wl_seat.get_keyboard
                    wire.send(event.object, 1, &[Uint(keyboard)]);
                }
            }
```

And this goes into `main`, above the line with `wl_surface.commit`:

```rust title="src/bin/window.rs: above the first commit"
    let seat = wire.bind("wl_seat", 1);
    let mut devices = 0;
```

## Focus

An app only gets events while it has the **focus**, and the compositor decides who has it. For the pointer, it is the surface below it. For the keyboard, it is the window you clicked last, on most desktops.

`enter` names the surface that gets the focus, `leave` ends it. Outside of that the app hears nothing, except perhaps whether Shift, Ctrl or Alt are down. A program that records what you type in other windows can't be a normal Wayland app.

## The pointer

| Event | Says |
|---|---|
| `enter` | The pointer is on this surface now, at this position |
| `motion` | It moved here |
| `button` | A button went down or up |
| `axis` | The wheel turned, or two fingers moved on the touchpad |
| `frame` | The events until here belong together. It came with version 5 of `wl_seat`, so our window doesn't get it |
| `leave` | It is gone |

Positions count from the top left corner of the surface. They are `fixed` numbers, so the pointer can be between two units, which matters on a scaled screen.

If you scroll diagonally, you get two `axis` events, one for each direction. Only at `frame` is the movement complete.

While you hold a button, the pointer stays with the surface where you pressed it, even outside of the window. That is why you can drag a scroll bar without staying exactly on it.

Let the rings follow the pointer:

```rust title="src/bin/window.rs: in the match"
            // wl_pointer.motion
            ("wl_pointer", 2) => {
                let _time = event.uint();
                let (x, y) = (event.int() as f32, event.int() as f32);
                picture.center = (x / 256.0, y / 256.0);
            }
```

## The keyboard

A key event has a number for the key, not a letter. 35 is the key with the H on an English keyboard. What it types depends on the layout, and on which other keys are down.

The **keymap** says that. It is a text of 77 kilobytes, so it comes as a file. These lines of a real one are about our key:

```text
<AC06> = 43;

key <AC06> {
    type[Group1] = "ALPHABETIC",
    symbols[Group1] = [ h, H ]
};
```

The key 43 is called AC06 (row C, counted from the space bar, the sixth key), and it types h or H. Why 43 and not 35? The format comes from X11, where all codes are 8 higher. Every app has to add 8 to what Wayland sends.

Almost nobody reads keymaps by hand. The library [xkbcommon](https://xkbcommon.org/) does it, also for the dead keys on a French keyboard and for layouts with four levels.

Shift is a key like any other. In addition, the compositor says which **modifiers** are active, so that everybody agrees on it. Somebody types a capital I:

```text
wl_keyboard#26.key(12, 9529, 42, 1)
wl_keyboard#26.modifiers(13, 1, 0, 0, 0)
wl_keyboard#26.key(14, 9549, 23, 1)
wl_keyboard#26.key(15, 9555, 42, 0)
wl_keyboard#26.modifiers(16, 0, 0, 0, 0)
wl_keyboard#26.key(17, 9573, 23, 0)
```

Key 42 is Shift, and 1 means pressed. Then the modifiers change to 1, which is Shift. Key 23 is pressed, and the app looks up "key 23 with Shift": I. The second number is a time in milliseconds.

**Key repeat is the app's job**, because only the app knows whether repeating makes sense at the moment. From version 4 on, the compositor says how it should be: `repeat_info(30, 400)` means 30 times per second, after 400 milliseconds. (From version 10 on, a compositor can do it instead. Then it announces a rate of 0, and sends key events with the state 2, "repeated".)

Our window needs one key, and Escape is 1 on every layout. So we can cheat and compare the number:

```rust title="src/bin/window.rs: in the match"
            // wl_keyboard.key
            ("wl_keyboard", 3) => {
                let (_serial, _time) = (event.uint(), event.uint());
                let (key, pressed) = (event.uint(), event.uint());
                if (key, pressed) == (1, 1) {
                    break;
                }
            }
```

The compositor doesn't pass on every key. Alt+Tab belongs to the desktop, and no app hears of it.

## Touch

Each finger has a number. `down` says where it landed, `motion` where it moved, `up` that it is gone, and `frame` closes a group. Like a held button, a finger stays with the surface that it first touched.

`cancel` is something that a mouse doesn't have. The compositor recognized a gesture, for example a swipe with three fingers. The app has to forget all fingers, and undo what they did.

## Serials: proof that the user did something

The first number of each key event above, from 12 to 17, is its serial. Some requests have to name one. That solves two problems:

- **Permission.** An app can only start a drag, open a menu or change the clipboard right after the user did something in it. An app in the background has no fresh serial.
- **Time.** While the request is on its way, you may have released the button already. The serial says which press the app means.

So this is how an app lets you drag its window:

```rust title="src/bin/window.rs: in the match"
            // wl_pointer.button
            ("wl_pointer", 3) => {
                let (serial, _time) = (event.uint(), event.uint());
                let (button, pressed) = (event.uint(), event.uint());
                if (button, pressed) == (0x110, 1) {
                    let args = [Uint(seat.unwrap()), Uint(serial)];
                    // xdg_toplevel.move
                    wire.send(toplevel, 5, &args);
                }
            }
```

`0x110` is the left button, 272. The numbers for buttons and keys come from the Linux kernel, from the file `input-event-codes.h`.

We drag the window, and then only click on it. The arrows are what the compositor sends. Pictures and movements are left out:

<Talk left="the compositor" right="our window">

```text
 -> wl_pointer#3.button(7, 48605, 272, 1)
```

A press, with the serial 7.

```text
xdg_toplevel#9.move(wl_seat#12, 7)
 -> wl_keyboard#13.leave(8, wl_surface#7)
 -> wl_pointer#3.leave(9, wl_surface#7)
```

"Move me, because of 7." The compositor checks that 7 was a press and that the button is still down. From here on it moves the window by itself, and the app hears nothing.

```text
 -> wl_keyboard#13.enter(10, wl_surface#7, array[0])
 -> wl_keyboard#13.modifiers(11, 0, 0, 0, 0)
 -> wl_pointer#3.enter(12, wl_surface#7, 240.00000000, 160.59765625)
```

The button was released, and the window has the focus again.

```text
 -> wl_pointer#3.button(13, 50124, 272, 1)
 -> wl_pointer#3.button(14, 50124, 272, 0)
xdg_toplevel#9.move(wl_seat#12, 13)
```

The click. When the request arrives, press 13 is over. The compositor ignores it, and the window doesn't stick to the mouse.

</Talk>

These requests want a serial:

| Request | Must come after |
|---|---|
| `xdg_toplevel.move`, `resize` | A press that is still held |
| `xdg_popup.grab` | A press or a key |
| `wl_data_device.set_selection` (copy) | An event that gave the app the focus, or a press or a key |
| `wl_data_device.start_drag` | A press that is still held |
| `wl_pointer.set_cursor` | The last `enter` of the pointer |

## The mouse pointer is your job, too

When the pointer enters a surface, the app says how it should look: an arrow, a hand, a text cursor. If it says nothing, as ours, nobody knows what you will see. Often it is the look that the pointer had before.

The old way is a small surface with a picture, given to `wl_pointer.set_cursor`. With the extension `cursor-shape`, the app only sends a number, and the compositor draws the pointer in its own style. Here the pointer enters the window of the editor Mousepad:

```text
wl_pointer#36.enter(38, wl_surface#23, 743.00000000, 480.00000000)
 -> wp_cursor_shape_device_v1#40.set_shape(38, 9)
```

The 9 is the text cursor, and the 38 is the serial of `enter`. Without the right serial, the compositor ignores the request.

## For games and drawing tablets

Extensions add what they need:

- **`relative-pointer`**: how far the mouse moved, even at the edge of the screen. A game turns the camera with it.
- **`pointer-constraints`**: hold the pointer in place, or keep it in an area.
- **`pointer-gestures`**: pinch and swipe on a touchpad.
- **`tablet`**: pens, with pressure and tilt.

## The finished window

Run it again. The rings follow the pointer, you can drag the window at any place, and Escape closes it.

![The rings follow the pointer](/img/wayland/window-input.webp)

That is a complete Wayland app, in about 400 lines and without a Wayland library.
