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

## Several desktops and halves

A virtual desktop is a number, `Window::space`. It exists while a window is on it or its screen shows it.

- **To move a window,** use `Server::move_to`. It takes the dialogs along, tells the app about its screen and passes on the focus.
- **Halves and quarters:** `Server::splits` has one split for each desktop of each screen. `set_split` keeps it between 20 and 80 %.
- **`Window::home`** is where a window goes back to once its monitor returns. Clear it when the user moves the window.

## From Android to the app

Every device ends in `move_pointer`, `button`, `scroll` or `key` of `Desktop`. Only [game controllers](#game-controllers) go around it.

- **Fingers become a mouse.** Many Linux apps don't understand touches, so `server/seat.rs` offers none. The gestures are in [Using the desktop](/docs/user/using-the-desktop). Our own parts get the real touches, through `touch_shell`.
- **Nothing is pressed before a finger moves or lifts.** Until then, it could become any gesture.
- **Except on a title bar or an edge that an app draws itself** (`is_handle`). There the finger presses at once, so that the app has us move or resize its window.
- **A pen is a mouse,** except in apps that use `zwp_tablet_manager_v2`. They get pressure and tilt instead of a pointer.
- **A key does nothing?** Android's keyboard and `adb shell input` send no scan code. Add it to the list in `keys.rs`.
- **Alt+Tab and Super** belong to Android. Since Android 16 QPR2, `KeyboardShortcutsPrompt.capture` asks for them. Before, it takes an accessibility service that the user turns on. If the service is slow, Android sends the key twice, and `is_new_key` drops one.

## Shortcuts and media keys

**A new shortcut** is a row in `SHORTCUTS` in `shell/shortcuts.rs`. Settings and menus read the same row. Its name is also its key in `localdesktop.json`: rename it, and the user's keys are lost.

- **Apps never see** the keys of a shortcut, nor any key while Super is held.
- **Media keys** go to the player that speaks MPRIS. Without one, Android gets them.

## Android's keyboard

- **It opens** after a tap, for a text field that is new or was tapped (`poll_keyboard` in `typing.rs`). Many apps report fields that nobody touched.
- **It types text.** `type_text` presses keys if the layout has them all, else it sends [text input](/docs/developer/wayland/sharing-between-apps#typing-without-keys). Never both, because apps mix up the order.
- **It never resizes an app.** That takes apps longer than the keyboard needs to slide in. `Shell::pan` moves the windows up instead, as far as the text cursor needs.
- **To check it,** record with [`screen_record`](/docs/developer/running-and-debugging#device-tools) and go through the frames. A black band or text that jumps is a bug.

If an emulator shows only the toolbar of its keyboard:

```sh
adb shell settings put secure show_ime_with_hard_keyboard 1
```

## Game controllers

A new button goes into `on_key` in `controllers.rs` and into `KEYS` in PRoot's `ext/controller.rs`. `adb shell input gamepad` reaches no game, but this does:

```sh
{
  echo '{"id":1,"command":"register","name":"Test pad","vid":1118,"pid":654,"bus":"usb",
    "configuration":[{"type":100,"data":[1,3]},{"type":101,"data":[304,305]},{"type":103,"data":[0,1]}],
    "abs_info":[{"code":0,"info":{"value":0,"minimum":-128,"maximum":127,"fuzz":0,"flat":0,"resolution":0}},
      {"code":1,"info":{"value":0,"minimum":-128,"maximum":127,"fuzz":0,"flat":0,"resolution":0}}]}'
  sleep 30    # start the game
  echo '{"id":1,"command":"inject","events":[1,304,1,0,0,0]}'; sleep 1    # press A
  echo '{"id":1,"command":"inject","events":[1,304,0,0,0,0]}'; sleep 1
} | adb shell uinput -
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

Windows:

- **`is_open` isn't `is_shown`.** The first is also true on a desktop that nobody sees.
- **`rest_rect` or `frame_rect`:** store the first, paint and compare with the second. They differ only while Android's keyboard is open.
- **`floating` counts from the corner of its screen,** `rest_rect` from that of the first screen.
- **The numbers of desktops have gaps.** What people read is the index in `Server::spaces`, plus one.
- **Places that an app tells** go through `Server::to_screen`, or they are wrong in a window that is painted smaller.
- **A dialog must be newer than its main window.** `Server::main_window` relies on it.
- **Don't close menus of the app that was clicked.** It does that itself, and would open them again.
- **Never wait for an app.** One that hangs stops everything. Read from it on a thread, or set a time limit.
- **Test with [Weston](/docs/developer/wayland/building-a-compositor) too.** We forgive mistakes of an app that others end it for, such as a picture before the first `configure`.
- **Try a phone's size:** `adb shell wm size 1080x2280` and `adb shell wm density 420`. `reset` in place of the number ends it.

Input:

- **Release what can be held** in `release_input`, or Ctrl stays down after a phone call. Android may never say that a key was lifted.
- **Pixels or points:** `gestures.rs` counts in pixels, everything after it in points.
- **While a button is held, the target stays.** Else a scroll bar is lost when the mouse leaves the window.
- **A window can move under a resting pointer.** Set `stale_layout`, and `hover_again` tells the apps.
- **The keyboard gets `enter` before the selection,** against the protocol. GTK 3 ignores selected text that it is offered before it has the keys.
- **Send a pen's `history()` too,** or quick lines get corners. But no extra motion before `up`: Firefox ends the line thin.
- **Letting the screen turn off resizes our window** (`Resized`). Don't count that as input.
- **`AudioManager.isMusicActive` is always true:** our own track never stops. Ask `Players::any_plays`.

## What doesn't work

- Touches in Linux apps.
- Games that keep the pointer inside an area (`ConfinePointer`). Locking it works.
- Making room for a floating keyboard, or for any before Android 11. Android doesn't tell us where they are.
- Sound keeps the screen on only from apps with MPRIS or an idle inhibitor.
- The buttons of a headset, unless the app is in front. There is no `MediaSession`.
- Game controllers in Chromium, which wants `/dev/input/js0`, and their vibration.
- A controller that is connected while RetroArch or Firefox runs. Both wait for `udevd`.

## Where to look

| File in `src/android/` | What |
|---|---|
| `app/event_loop.rs` | Input as it comes from Android |
| `desktop/mod.rs` | Who gets it |
| `desktop/windows.rs` | Order, focus, places and sizes |
| `desktop/places.rs` | Where apps open again, stored in `~/.config/localdesktop-windows.json` |
| `desktop/gestures.rs`, `keys.rs`, `typing.rs` | Fingers, keymap, Android's keyboard |
| `desktop/shell/shortcuts.rs`, `dbus/players.rs` | Shortcuts, media keys |
| `desktop/shell/spaces.rs`, `shell/split.rs` | Sliding and pictures of desktops, the edge between halves |
| `desktop/shell/pan.rs` | Room for Android's keyboard |
| `desktop/server/` | What apps are told: `seat.rs`, `pen.rs`, `idle.rs` |
| `controllers.rs`, `Controllers.java`, `proot/src/ext/controller.rs` | Game controllers |
