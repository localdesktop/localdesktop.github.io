---
title: Using the desktop
description: The dock, the menu bar, windows, touch gestures, the keyboard, sound and the clipboard in Local Desktop on a phone or tablet.
---

At the bottom is the **dock** with your apps, at the top the **menu bar**. This page is about Local Desktop's own desktop. Touch gestures, sound, and copy and paste work the same with the [other desktops](/docs/user/choosing-a-desktop).

## Open apps

Tap an app in the dock to open it. The first button, **Applications**, shows all apps: scroll to the one you want, or type a part of its name.

- A white mark under an app means that it's open. Tap it to bring its window to the front, or to put it away if it's there already.
- Touch and hold an app for its menu. **Keep in dock** and **Remove from dock** decide what stays in the dock.
- Slide an app along the dock to change the order.

If a window covers the dock, tap the very bottom edge of the screen to see it.

## The menu bar

- **The bear** on the left has the menu of the desktop: **Applications**, **All windows**, **Settings**, **Restart desktop** and **Quit**.
- **The app in front** has its name and its menus next to the bear. Without room for them, on a phone for example, they are all in the menu of its name.
- **The clock** and the symbols on the right open the status menu, with dark mode, the volume, the wireless display and your notifications. A bell means there are new ones.

![The status menu](/img/phone-status.webp#step) ![All windows](/img/phone-windows.webp#step)

## Windows

On a phone, windows fill the screen. On a tablet or a monitor, you can arrange them:

- **Move:** drag the title bar. At the top edge of the screen the window gets full size, at a side it gets half of the screen, in a corner a quarter.
- **Resize:** drag an edge or a corner.
- **Full size and back:** tap the title bar twice.
- **More:** touch and hold the title bar, or open the **Window** menu in the menu bar.

**All windows**, in the menu of the bear, shows everything that is open. Tap a window to go to it, or tap its **X** to close it.

On a phone, **Files** and **Settings** hide the list on their left side. The button at the top left of the window shows it.

## Touch gestures

Your finger works like a mouse pointer that jumps to wherever you touch.

| Gesture | Does |
|---|---|
| Tap | Left click |
| Slide one or two fingers | Scroll |
| Touch and hold, then lift | Right click (opens context menus) |
| Touch and hold, then slide | Drag, for example to select text |
| Tap with two fingers | Right click |
| Tap with three fingers | Middle click |
| Pinch | Zoom, in apps that can do it |

Android's back gesture closes an open menu.

## Mouse and touchpad

Plug in a USB mouse or pair a Bluetooth one, and it works as on a PC. This is the most comfortable way to use apps with small buttons, like GIMP.

## Keyboard

### The Android keyboard

Tap a text field, and your phone's own keyboard slides over the desktop. If it would cover what you type, the window moves up. Swipe back to put the keyboard away.

If an app doesn't bring up the keyboard by itself, tap the clock and then **Keyboard**.

In the Terminal, a row with `Esc`, `Tab`, `Ctrl`, `Alt`, the arrows and a few symbols sits above the keyboard. For `Ctrl+C`, tap **Ctrl**, then `c`.

![The Terminal with its extra keys above the Android keyboard](/img/phone-terminal.webp#step)

### A physical keyboard

A USB or Bluetooth keyboard works out of the box, and it's by far the best way to type for a long time. For `Alt+Tab` and the other shortcuts of the desktop, see [Using a physical keyboard](/docs/user/using-a-physical-keyboard).

## Screen size and rotation

The desktop fills the screen, and follows when you rotate the phone or unfold it. Text and buttons are about as large as in your Android apps. Too small or too large? Change **Size** in [Settings](/docs/user/changing-settings).

## Sound

Linux apps play on your phone's speaker, headphones or Bluetooth headset, like any other app. Use Android's volume buttons, or tap the clock for the volume.

The microphone is not supported yet.

## Copy and paste

The clipboard is shared between Android and Linux:

- **Text and images:** work both ways.
- **Files:** drag them instead, see [Sharing files with Android](/docs/user/sharing-files-with-android#drag-and-drop).
- **Passwords:** items that a Linux password manager marks as sensitive aren't sent to Android.

## When you switch to another app

The screen stays on while Local Desktop is open. When you switch to another app, the desktop stops drawing and the sound pauses, to save battery, but your Linux apps keep running. Come back and everything is where you left it.

Android can still close Local Desktop if it needs the memory, or because of the phantom process killer on Android 12 and newer. See [Read this if you use Android 12 or newer](/docs/user/getting-started#read-this-if-you-use-android-12-or-newer).

On an [external display](/docs/user/using-an-external-display), the picture and the sound go on while you use other apps on the phone.

## Quit

Save your work, then choose **Quit** in the menu of the bear. It closes Local Desktop and all its Linux apps. **Restart desktop** closes them too, and starts the desktop again.
