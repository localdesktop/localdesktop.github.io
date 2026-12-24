---
title: Handling windows and input
description: How windows are placed, and how fingers, mice and keyboards on Android become clicks, scrolling and text in Linux apps.
---

Linux apps expect a mouse and a keyboard. Android has fingers, and a keyboard that sends text instead of keys.

![How input gets from Android to an app](/img/inside/input.svg)

## One list of windows

`Server::windows` has all windows from bottom to top, Linux apps and [our own](/docs/developer/inside/writing-our-own-apps) alike. The top one gets the keys.

- **To the front:** always with `raise`. It takes a dialog and its main window along.
- **A size is a question,** and the [app decides](/docs/developer/wayland/behaving-like-a-window#who-decides-how-big-a-window-is). While an edge is dragged, `configure` in `server/toplevel.rs` waits for each answer. Else a slow app would still be resizing after you let go.
- **An app that can't get as small as its place** is painted smaller (`Window::shrink`).
- **Menus of Linux apps:** `Positioner::place_along` flips, slides or shrinks them until they fit.

<!-- part: monitors -->

## From Android to the app

Every device ends in `move_pointer`, `button`, `scroll` or `key` of `Desktop`.

- **Fingers become a mouse.** Many Linux apps don't understand touches, so `server/seat.rs` offers none. The gestures are in [Using the desktop](/docs/user/using-the-desktop). Our own parts get the real touches, through `touch_shell`.
- **Nothing is pressed before a finger moves or lifts.** Until then, it could become any gesture. How far and how long are Android's own limits.
- **Except on the top 46 points** of a window that draws its own title bar (`is_handle`). There the finger presses at once, so that the app has us move its window.
- **A key does nothing?** Android's keyboard and `adb shell input` send no scan code. Add it to the list in `keys.rs`.
- **Shortcuts** are in `shell/shortcuts.rs`. Apps never see their keys, nor any key while Super is held.
- **Alt+Tab and Super** belong to Android. Since Android 16 QPR2, `KeyboardShortcutsPrompt.capture` asks for them. Before, it takes an accessibility service that the user turns on. If the service is slow, Android sends the key twice, and `is_new_key` drops one.

<!-- part: paper -->

## Android's keyboard

- **It opens** after a tap, for a text field that is new or was tapped (`poll_keyboard` in `typing.rs`). Many apps report fields that nobody touched.
- **It types text.** `type_text` presses keys if the layout has them all, else it sends [text input](/docs/developer/wayland/sharing-between-apps#typing-without-keys). Never both, because apps mix up the order.
- **It never resizes an app.** That takes apps longer than the keyboard needs to slide in. `Shell::pan` moves the windows up instead, as far as the text cursor needs.
- **To check it,** record with [`screen_record`](/docs/developer/running-and-debugging#device-tools) and go through the frames. A black band or text that jumps is a bug.

If an emulator shows only the toolbar of its keyboard:

```sh
adb shell settings put secure show_ime_with_hard_keyboard 1
```

## Testing Alt+Tab

`press_key` goes around the accessibility service. Android's `uinput` makes a real keyboard, for as long as the command runs:

```sh
all=$(seq -s, 1 127 | sed 's/,$//')
key() { echo '{"id":1,"command":"inject","events":[1,'$1','$2',0,0,0]}'; sleep 0.1; }
{
  echo '{"id":1,"command":"register","name":"Test keyboard","vid":1133,"pid":2,"bus":"usb",
    "configuration":[{"type":100,"data":[1]},{"type":101,"data":['$all']}]}'
  sleep 3
  key 56 1; key 15 1; key 15 0    # hold Alt, press Tab
  sleep 1
  key 56 0; sleep 1               # let go of Alt
} | adb shell uinput -
```

`adb shell am force-stop` and `app_stop` turn the service off.

## Traps

- **Release what can be held** in `release_input`, or Ctrl stays down after a phone call. Android may never say that a key was lifted.
- **Never wait for an app.** One that hangs stops everything. Read from it on a thread, or set a time limit.
- **`rest_rect` or `frame_rect`:** store the first, paint and compare with the second. They differ only while Android's keyboard is open.
- **Pixels or points:** `gestures.rs` counts in pixels, everything after it in points.
- **Places that an app tells** go through `Server::to_screen`, or they are wrong in a window that is painted smaller.
- **While a button is held, the target stays.** Else a scroll bar is lost when the mouse leaves the window.
- **Don't close menus of the app that was clicked.** It does that itself, and would open them again.
- **A dialog must be newer than its main window.** `Server::main_window` relies on it.
- **Try a phone's size:** `adb shell wm size 1080x2280` and `adb shell wm density 420`. `reset` in place of the number ends it.

## What doesn't work

- Touches in Linux apps.
- Games that keep the pointer inside an area (`ConfinePointer`). Locking it works.
- Making room for a floating keyboard, or for any before Android 11. Android doesn't tell us where they are.

## Where to look

| File in `src/android/` | What |
|---|---|
| `app/event_loop.rs` | Input as it comes from Android |
| `desktop/mod.rs` | Who gets it |
| `desktop/windows.rs` | Order, focus, places and sizes |
| `desktop/gestures.rs`, `keys.rs`, `typing.rs` | Fingers, keymap, Android's keyboard |
| `desktop/shell/pan.rs` | Room for Android's keyboard |
| `desktop/server/` | What apps are told |
