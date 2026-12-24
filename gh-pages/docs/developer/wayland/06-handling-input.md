---
title: Handling input
description: Seats, focus, pointer, keyboard and touch events in Wayland, what a keymap is and why it arrives as a file, what serials are for, and how a window is moved and gets its mouse pointer.
---

After this page your window reacts to the mouse and the keyboard, and you know why so many messages carry a number called serial.

## The seat

A **seat** (`wl_seat`) is a person in front of the computer: one pointer, one keyboard, perhaps a touchscreen. If you connect three mice, they still move one pointer, so an app sees one.

The seat first says what it has. It is one number, in which 1 stands for a pointer, 2 for a keyboard and 4 for a touchscreen. When a device comes or goes, the seat says the whole list again. So this arm creates an object only for what wasn't there before:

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

It needs the seat itself, and a place to remember the list. Both go into `main`, above the line with `wl_surface.commit`:

```rust title="src/bin/window.rs: above the first commit"
    let seat = wire.bind("wl_seat", 1);
    let mut devices = 0;
```

## Focus

An app only gets events while it has the **focus**, and the compositor decides who has it. For the pointer, it is the surface below it. For the keyboard, it is the window you clicked last, on most desktops.

Both have an event `enter`, which names the surface, and an event `leave`. In between the app hears everything, and outside of that nothing, except perhaps whether Shift, Ctrl or Alt are down. A program that records what you type in other windows can't be a normal Wayland app.

## The pointer

| Event | Says |
|---|---|
| `enter` | The pointer is on this surface now, at this position |
| `motion` | It moved here |
| `button` | A button went down or up |
| `axis` | The wheel turned, or two fingers moved on the touchpad |
| `frame` | The events until here belong together. It came with version 5 of `wl_seat`, so our window doesn't get it |
| `leave` | It is gone |

Positions count from the top left corner of the surface. They are `fixed` numbers, a whole number that you divide by 256. So the pointer can be between two units, which matters on a scaled screen.

`frame` is there because one movement can cause several events. If you scroll diagonally, you get two `axis` events, one for each direction. Only at `frame` is the movement complete.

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

A key event has a number for the key, not a letter. On this keyboard 35 is the key with the H on it. What it types depends on the layout, and on which other keys are down.

The **keymap** says that. It is a text of 77 kilobytes, so it comes as a file. These lines of a real one are about our key:

```text
<AC06> = 43;

key <AC06> {
    type[Group1] = "ALPHABETIC",
    symbols[Group1] = [ h, H ]
};
```

The key with the code 43 is called AC06 (row C, counted from the space bar, and in it the sixth key), and it types h or H. But we got 35? The keymap format comes from X11, where all codes are 8 higher. Every app has to add 8 to what Wayland sends.

Almost nobody reads keymaps by hand. The library [xkbcommon](https://xkbcommon.org/) does it, also for the dead keys on a French keyboard and for layouts with four levels.

Shift is a key like any other. In addition, the compositor says which **modifiers** are active, so that everybody agrees on it. These are the keyboard events when somebody types a capital I in Mousepad:

```text
wl_keyboard#26.key(12, 9529, 42, 1)
wl_keyboard#26.modifiers(13, 1, 0, 0, 0)
wl_keyboard#26.key(14, 9549, 23, 1)
wl_keyboard#26.key(15, 9555, 42, 0)
wl_keyboard#26.modifiers(16, 0, 0, 0, 0)
wl_keyboard#26.key(17, 9573, 23, 0)
```

Key 42 is Shift, and 1 means pressed. Then the modifiers change to 1, which is Shift. Key 23 is pressed, and the app looks up "key 23 with Shift": I. The second number is a time in milliseconds.

**Key repeat is the app's job.** The compositor only says how it should be, from version 4 on: `repeat_info(30, 400)` means 30 times per second, after 400 milliseconds. The app starts a timer. Only the app knows whether repeating makes sense at the moment. (From version 10 on, a compositor can do it instead. Then it announces a rate of 0, and sends key events with the state 2, "repeated".)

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

By the way, the compositor doesn't pass on every key. Alt+Tab belongs to the desktop, and no app hears of it.

## Touch

Each finger has a number. `down` says where it landed, `motion` where it moved, `up` that it is gone, and `frame` closes a group, as with the pointer.

Like a held button, a finger stays with the surface that it first touched. And there is one event that a mouse doesn't have: `cancel`. It means that the compositor recognized a gesture, for example a swipe with three fingers. The app has to forget all fingers, and undo what they did.

Many desktop programs can't handle touch at all. So Local Desktop turns fingers into pointer events, and its apps think that you have a mouse.

## Serials: proof that the user did something

You have met serials already. `ack_configure` and `pong` send one back, so that the compositor knows what you answer. With input they do more.

Look at the log above again. The first number of each event, from 12 to 17, is its serial. Some requests have to name one. Here is why:

![A person presses on the window. The compositor sends the button event with the serial 18. The app asks to be moved and names 18. The compositor checks that 18 was a press and that the button is still down. From then on it moves the window by itself.](/img/wayland/serial.svg)

This solves two problems:

- **Permission.** An app can only start a drag, open a menu, or change the clipboard right after the user did something in it. An app in the background has no fresh serial, so it can't.
- **Time.** While the request is on its way, you may have released the button already. The serial says which press the app means. If that one is over, the compositor ignores the request, and the window doesn't stick to your mouse.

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

`0x110` is the left button. The numbers for buttons and keys come from the Linux kernel, from the file `input-event-codes.h`.

These requests want a serial:

| Request | Must come after |
|---|---|
| `xdg_toplevel.move`, `resize` | A press that is still held |
| `xdg_popup.grab` | A press or a key |
| `wl_data_device.set_selection` (copy) | An event that gave the app the focus, or a press or a key |
| `wl_data_device.start_drag` | A press that is still held |
| `wl_pointer.set_cursor` | The last `enter` of the pointer |

## The mouse pointer is your job, too

When the pointer enters a surface, the app says how it should look: an arrow, a hand, a text cursor. If it says nothing, as in our window, nobody knows what you will see. Often it is the look that the pointer had before.

The old way is a small surface with a picture, given to `wl_pointer.set_cursor`. The new way is the extension `cursor-shape`: the app only sends a number, and the compositor draws the pointer in its own style. Here the pointer enters the window of Mousepad, on the compositor Sway:

```text
wl_pointer#36.enter(38, wl_surface#23, 743.00000000, 480.00000000)
 -> wp_cursor_shape_device_v1#40.set_shape(38, 9)
```

The 9 is the text cursor, and the 38 is the serial of `enter`. Without the right serial, the compositor ignores the request.

## For games and drawing tablets

Some apps need more, and extensions add it:

- **`relative-pointer`**: how far the mouse moved, even at the edge of the screen. A game turns the camera with it.
- **`pointer-constraints`**: hold the pointer in place, or keep it in an area.
- **`pointer-gestures`**: pinch and swipe on a touchpad.
- **`tablet`**: pens, with pressure and tilt.

## The finished window

Run it again. The rings follow the pointer, you can drag the window at any place, and Escape closes it.

![The window after the pointer moved: the center of the rings is where the pointer was](/img/wayland/window-input.webp)

That is a complete Wayland app, in about 400 lines and without a Wayland library. Toolkits do the same, with more care for each case.
