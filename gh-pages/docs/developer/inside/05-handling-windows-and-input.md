---
title: Handling windows and input
description: How Local Desktop places windows, and how fingers, mice, pens and keyboards on Android become clicks, scrolling and text in Linux apps.
---

Two questions come up with every touch and every key: what does it mean, and who gets it? The answers depend on the windows, so this page covers both: the window manager in `src/android/desktop/windows.rs`, and the way input takes from Android to a Linux app or to one of our own.

It builds on two pages of the Wayland guide: [Behaving like a window](/docs/developer/wayland/behaving-like-a-window) and [Handling input](/docs/developer/wayland/handling-input).

## One list of windows

`Server::windows` holds all windows, from bottom to top. The content of a window is either a Linux app or an app of ours, but moving, snapping and closing work the same for both, so there is only one copy of that code.

**The top window has the focus.** `raise` sorts the list and then gives the keys to whatever is on top. A click raises the window under it, and still arrives in the app. If a window closes or is minimized, the next one below it takes over.

A dialog and its main window are a family. They are raised and minimized together, and a dialog stays above its parent. The code relies on a dialog being newer than its parent, so a client that asks for anything else is ignored.

## Where windows go

A new window opens in the middle, each one a little further down and to the right, and a dialog opens over its parent. On a phone there is no room for windows side by side, so a window opens maximized if the space between the bar and the dock is less than 720 points wide or 480 high, or if the window wants nearly all of it. Dialogs, and windows that can't be resized, never do. A maximized window still remembers a smaller size for the moment you drag it away from the edges. (A [point](/docs/developer/inside/drawing-the-desktop#sharp-text-at-every-size) is a pixel before scaling.)

Dragging a window to the left or right edge fills half of the screen, a corner fills a quarter, and the top edge maximizes. If the screen is less than 720 points wide, half of it is too little for most apps. Dragging to the sides does nothing there, and the menu of a window leaves out **Left half** and **Right half**. A window that already is a half or a quarter, or becomes one through Super and an arrow key, gets the full width (`place_rect`), and is a half again once the screen is wide enough.

When the screen gets smaller, because you turn the phone or unplug a monitor, `arrange` moves and shrinks windows until they fit. Each keeps its old place in `home`, and goes back there when there is room again. Android's keyboard doesn't count as a smaller screen, see [below](#making-room-for-the-keyboard).

## Sizes are a conversation

We can't set the size of a Linux window. We ask, and the app [answers with a picture](/docs/developer/wayland/behaving-like-a-window#who-decides-how-big-a-window-is) of that size or another one. `configure` in `server/toplevel.rs` asks only if something changed, and while you drag an edge it waits for each answer:

```rust
// Asking for more sizes than it can draw at would only pile up.
let waits = |last: &Resize| acknowledged < Some(last.serial);
if client.sent == new || (resizes && client.resize.as_ref().is_some_and(waits)) {
    return;
}
```

Otherwise a slow app would draw dozens of sizes, and still be resizing after you let go. `fit` handles an app that chose another size, for example a terminal that only takes whole lines: the edge you drag follows the app, and the opposite one stays where it is. What you see until the picture comes is explained in [Waiting for the new size](/docs/developer/inside/drawing-the-desktop#waiting-for-the-new-size).

Some apps have a smallest size that is larger than their place, above all on a phone. `Window::shrink` then draws the whole window smaller, and `announce_scale` tells the app, so that its text can stay sharp. In such a window, a point of the app is smaller than a point of the screen, so use `Server::to_screen` for any place that an app tells you.

## Menus must fit

A menu of a Linux app is a [popup](/docs/developer/wayland/behaving-like-a-window#menus), and it may be larger than its window. The app says where it wants the menu and what we may do if there is no room between the top bar and the dock or Android's keyboard. `Positioner::place_along` tries that in order, once for each direction: flip it to the other side, slide it, shrink it.

One rule looks strange in `close_popups`: a click closes the open menus of all apps except the one that was clicked. That app closes its menu by itself. If we did it as well, a click on the button of an open menu would close it and open it again.

## From Android to the pointer

![Fingers, mice, keyboards and Android's on-screen keyboard are translated first. Then the desktop looks at what is under the pointer and which window has the keys, and passes the event on to a Linux app or to the shell and our own apps.](/img/inside/input.svg)

All devices end in the same few methods of `Desktop`: `move_pointer`, `button`, `scroll` and `key`. `app/event_loop.rs` irons out what Android and its vendors do differently:

- A pen is a mouse with one button. While you hold the button on its side, touching the screen is a right click.
- The trackpad of Samsung DeX reports fingers, but from a mouse.
- Android turns two fingers on a touchpad into one finger that drags, or into two that move apart. We turn that back into scrolling and zooming.

`Desktop::hover` then finds out who is under the pointer, and `over` keeps the answer: a Linux app, something of ours, or nothing. **While a button is held, that doesn't change.** Otherwise you would lose a scroll bar as soon as the mouse leaves the window. When windows move under a resting pointer, `hover_again` tells an app only if something is different, or one that draws on each movement would never come to rest.

A game that locks the pointer gets only how far it moved. On the phone's own screen, that ends at the edge, so such games work best with a monitor, where the mouse is captured. Keeping the pointer inside an area (`ConfinePointer` in `seat.rs`) isn't supported.

## Fingers

Most Linux desktop apps were made for a mouse, and many don't understand touches. So `server/seat.rs` tells apps that there is a pointer and a keyboard, but no touch screen, and `gestures.rs` turns fingers into what a mouse and a touchpad do:

| Fingers | On the phone's screen | As a trackpad for another display |
|---|---|---|
| Tap | Click | Click |
| Move | Scroll | Move the pointer |
| Hold, then lift | Right click | Right click |
| Hold, then move | Drag | Drag |
| Two, move | Scroll | Scroll |
| Two, apart or together | Zoom | Zoom |
| Two, tap | Right click | Right click |
| Three, tap | Middle click | Middle click |

An app doesn't lose much this way. Scrolling arrives as finger scrolling, with an event when the fingers lift, so apps that can coast on do it. Zooming arrives as a touchpad pinch.

A finger that has just landed could still become any of these, so no button is pressed until it moves on or lifts. How far it has to move, and how long it has to stay for a long press, are Android's own limits, so the desktop feels like other apps on the phone.

Our own parts get the real touches instead, through `touch_shell`. The finger that lands on a title bar moves the window at once. But some apps draw their title bar themselves, and we can't tell it from the rest of the window. So a finger on the top 46 points of such a window (`is_handle`) presses the mouse button at once, and the app then asks us to move its window. Without this rule, you would scroll instead.

## Keys

A Linux app wants the number of a key (its scan code) and a [keymap](/docs/developer/wayland/handling-input#the-keyboard) that says what the key means. A real keyboard gives us the scan code. Android's keyboard and `adb shell input` only have Android's own key codes, so `scancode` in `keys.rs` has a list to translate them. If one of their keys does nothing, look there first: a key that has no scan code and isn't on the list is ignored.

`keys.rs` builds the keymap from the layout in the settings and the files that Linux has for it, and shares it with all apps. Our own apps use the same one. Linux apps repeat a held key on their own, so the repeats of Android are dropped, and `poll_repeat` does it for our apps.

**Alt+Tab and the Meta key (Super in Linux) never reach a normal Android app.** Android keeps them for itself. The way around it is an accessibility service, which gets all keys of a real keyboard first. `accessibility.rs` takes them only while Local Desktop is in front on the phone, also when the desktop itself is on a monitor, and leaves volume, brightness and power to Android. The user has to turn the service on. `KeyboardShortcutsPrompt` asks for that once, when the desktop opens and a real keyboard is connected, and again if you choose **Set up** in the keyboard settings of the desktop. If our answer takes too long, Android gives the same key to the window as well, so `is_new_key` drops the second one.

Then `shell/shortcuts.rs` gets a look at the key. If it belongs to a shortcut, apps never hear of it, neither when it is pressed nor when it is let go (`held_back`). While Super is held, no key reaches an app, because some would type it.

## Android's keyboard

On a phone, the keyboard should come up when you tap a text field. But we only see a tap on a picture. Apps that support [text input](/docs/developer/wayland/sharing-between-apps#typing-without-keys) tell us about their fields, though many do it for a field that you never touched. So `poll_keyboard` in `typing.rs` wants both: a recent tap by a finger or pen, and a text field that is new or where you tapped. If an app doesn't tell where its cursor is, the mouse cursor for text is enough of a hint.

What you type arrives as text, not as keys. `type_text` presses the keys for it if the layout has them all, because that works in every app. For other text, such as emoji or Chinese, it uses text input. It never mixes the two, because apps don't keep them in order. An app without text input only gets the characters that have a key. Android keyboards also change words that they already wrote, so `PhoneKeyboard.java` sends only the difference: what to remove before the cursor, and what to write there.

## Making room for the keyboard

The keyboard covers a large part of the screen, often with the text field in it. The obvious answer is to make the windows smaller. But then every app has to lay out its page again, and that takes far longer than the keyboard needs to slide in. You would see black bands, blank pages and jumping text, each time it opens or closes.

So **the keyboard never resizes an app.** It slides over the dock and the windows, and the windows move up only as far as the text cursor needs. For a field at the top of the screen, nothing moves at all.

1. `PhoneKeyboard.java` follows the keyboard. Android first says where it will come to rest and then, through `WindowInsetsAnimation`, how much it covers in each frame.
2. `Shell::pan` in `shell/pan.rs` looks for the text cursor. Our own apps know theirs, and Linux apps tell it through text input. Some do that only once you type, and some never, so until then the line that you tapped counts.
3. `lift` in `windows.rs` finds the smallest move that brings the cursor into `in_sight`, the part of the screen that is left. The result is `Server::pan`.

So a window has two places: `rest_rect`, where it belongs while the keyboard is away, and `frame_rect`, where it is now. Their size is the same, which is why an app never hears of the keyboard:

```rust
/// Where it is on the screen now, with its title bar.
pub fn frame_rect(&self, server: &Server) -> Rect {
    self.rest_rect(server).translate(vec2(0.0, -server.pan))
}
```

- **Nothing moves away under your finger.** While a menu of ours is open or a button is held, the windows don't follow the cursor. Below the cursor of a Linux app we leave 100 points for a list of suggestions, but only while the keyboard comes up, not when you tap somewhere later.
- **Menus stay in the visible part**, those of Linux apps through `in_sight` and ours through egui's `safe_area_insets`. If less than 320 points are left, as on a phone on its side, the top bar slides away and the windows follow it.
- **The Terminal's [extra keys](/docs/developer/inside/writing-our-own-apps#terminal)**, a strip on top of the keyboard, count as a part of it (`Shell::covered`).
- **With a real keyboard, Android may only show a low toolbar, and that stays.** This is the only case that still makes the desktop smaller. `set_keyboard_inset` in `typing.rs` takes anything up to a fifth of the window's height for a toolbar.
- **A floating keyboard moves nothing**, because Android reports that it covers nothing. That would suit a desktop well, but we can't ask for it: whether the keyboard floats is up to its user.

The price is that the bottom of a maximized window stays behind the keyboard until you close it or the cursor goes there. Android tells us all this since version 11. Before that, nothing moves.

## Copying and dragging

Text and pictures are shared with Android's clipboard in both directions, by `clipboard.rs`. Android lets an app read the clipboard only while it has the focus, so we look when you come back to the app. A hash of the last content (`SHARED`) keeps it from going back and forth forever.

What was copied stays available after its app is closed, up to 512 KB of text or 32 MB for a picture. A thread reads it from the app that has it, because an app that hangs must not freeze the desktop. Content that a password manager marks as secret isn't passed on to Android.

The Wayland protocol wants us to offer the clipboard to an app before we give it the keys. `focus_keyboard` in `seat.rs` does it the other way around, because GTK 3 ignores selected text that comes before the keys.

Drag and drop works between Linux apps, our own apps and Android. All three share one model, which [Writing our own apps](/docs/developer/inside/writing-our-own-apps#drag-and-drop) explains.

## Trying it out

`tap`, `swipe`, `mouse` and `press_key` of the [maintainer tools](/docs/developer/using-the-maintainer-tools) can do most of it. To see what an app gets from us, start it with [`WAYLAND_DEBUG=1`](/docs/developer/wayland/reading-protocols-and-logs#listening-in).

Keys from `press_key` go around the accessibility service, so they can't test Alt+Tab. For that you need a real keyboard, or Android's `uinput`, which makes a virtual one. It exists for as long as the command runs:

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

`key` takes a scan code, and 1 or 0 for down or up. Check first that the service is on in Android's accessibility settings: `adb shell am force-stop` turns it off, and so do `app_stop` and `app_start --restart` of the maintainer tools.

The on-screen keyboard slides too fast to judge by eye, and a screenshot only shows the end. Record it, and step through the frames:

```sh
adb shell screenrecord --time-limit 6 /sdcard/keyboard.mp4 &
sleep 1.5                               # until it records
adb shell input tap 800 137             # where a text field is
sleep 2
adb shell input keyevent KEYCODE_BACK   # closes the keyboard
wait
adb pull /sdcard/keyboard.mp4
ffmpeg -i keyboard.mp4 -fps_mode passthrough -enc_time_base demux frame-%03d.png
```

Only the keyboard may move, and the windows if they have to. A black band, an empty part of a page or text that jumps is a bug, also while it closes. If an emulator shows only the toolbar, it takes your computer's keyboard for a real one: `adb shell settings put secure show_ime_with_hard_keyboard 1` brings the whole keyboard.

## Traps

- **Things get lost.** Android can take the focus away in the middle of a gesture and never tell that a finger or key was lifted. `release_input` lets go of everything then. If you add something that can be held, release it there, or Ctrl stays down after a phone call.
- **Never wait for an app.** One that hangs would [stop everything](/docs/developer/inside/starting-up#which-thread-runs-what). Read from it on another thread, as the clipboard does, or look again each time the loop wakes up and set a time limit, as we do for a new size.
- **`rest_rect` or `frame_rect`.** Store the first, but paint and find what is under a finger with the second. If you mix them up, everything looks right until the keyboard opens. To store a point of the screen, add `Server::pan`, as `drag` does.
- **Pixels and points.** Android and `gestures.rs` count in pixels, everything after that in points. Divide by `screen.scale` once.
- **Small screens.** Try your change on a phone-sized screen as well. `adb shell wm size 1080x2280` and `adb shell wm density 420` turn an emulator into one, and `reset` in place of the number brings it back.

## Where to look

| File in `src/android/` | What |
|---|---|
| `app/event_loop.rs` | Input as it comes from Android |
| `desktop/mod.rs` | Who gets it: `hover`, `button`, `touch`, `gesture`, `key` |
| `desktop/windows.rs` | Stacking, focus, placing, moving and resizing |
| `desktop/gestures.rs`, `desktop/keys.rs`, `desktop/typing.rs` | Fingers, keymap, what Android's keyboard types |
| `desktop/shell/pan.rs`, `java/.../PhoneKeyboard.java` | Making room for Android's keyboard |
| `desktop/server/` | What apps are told: `toplevel.rs`, `popup.rs`, `seat.rs`, `text_input.rs`, `data.rs`, `drag.rs`, `pinch.rs` |
| `accessibility.rs`, `clipboard.rs`, `java/` | The keyboard service, the clipboard, and their Java halves |

Monitors and wireless displays have their own page: [Using other screens](/docs/developer/inside/using-other-screens).
