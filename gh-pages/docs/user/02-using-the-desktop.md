---
title: Using the desktop
description: Windows, touch gestures, the keyboard, Files, the Terminal and screenshots of Local Desktop on a phone, tablet or monitor.
---

This is Local Desktop's own desktop. Touch gestures are the same on [the others](/docs/user/choosing-a-desktop).

## Dock and menu bar

![The menu of the symbols next to the clock](/img/keys-player.webp#boxed)

- **Applications, and [search](/docs/user/searching):** the first button of the dock.
- **Add an app to the dock:** touch and hold it, then **Keep in dock**.
- **Sort the dock:** drag an app. With a finger, hold it first.
- **A window covers the dock:** tap the bottom edge of the screen.
- **Menus of an app on a phone:** all in the menu with its name.
- **Volume, dark mode, notifications:** tap the symbols next to the clock.
- **Symbols of apps in the bar:** touch and hold for their menu. On a phone, several share one arrow.

## Windows

![All windows](/img/phone-windows.webp#step)

On a phone, windows fill the screen. On a tablet or a monitor:

| To | Do this |
|---|---|
| Move | Drag the title bar |
| Resize | Drag an edge or a corner |
| Fill the screen, and back | Tap the title bar twice |
| Fill half of the screen | Drag the title bar to the left or right edge |
| Fill a quarter | Drag the title bar into a corner |
| Resize two halves together | Drag the edge between them. Tap it twice to center it |
| Go to another window | **All windows**, in the menu of the bear |

## Several desktops

<!-- picture: monitors-desktops.webp, first frame of the clip monitors-desktops.mp4: two halves, then a window goes to a second desktop -->

- **Another desktop:** the plus in **All windows**.
- **Move a window:** in **All windows**, drag it onto the plus or a desktop. Or use **Move to**, in the menu **Window**.
- **Close a desktop:** its windows go to the one next to it.

## Files on the desktop

Choose a folder in **Settings** > **General** > **Desktop folder**, or **Show on the desktop** in the menu of a folder.

- **Add an app:** **Add to desktop**, in its menu in **Applications**.
- **Sort by**, in the menu of an empty spot, changes the order. You can't move icons to other places.

## Touch gestures

| Gesture | Does |
|---|---|
| Tap | Left click |
| Tap with two fingers, or touch and hold | Right click |
| Tap with three fingers | Middle click |
| Slide | Scroll |
| Touch and hold, then slide | Drag, select text |
| Pinch | Zoom, in apps that can do it |
| Android's back gesture | Close a menu |

**A cursor for small things:** tap the symbols next to the clock, then **Trackpad**. The screen then works like [the trackpad for a monitor](/docs/user/using-an-external-display#trackpad-gestures).

## Android's keyboard

![The Terminal with its extra keys](/img/phone-terminal.webp#step)

- **It doesn't open:** tap the symbols next to the clock, then **Keyboard**.
- **`Ctrl+C` in the Terminal:** tap **Ctrl**, then `c`.

With a real keyboard, there are [shortcuts](/docs/user/using-a-physical-keyboard).

## Files

<!-- picture: files-tabs.webp, Files with two tabs and a folder under Favorites, as #boxed -->

- **Sidebar on a phone:** the button at the top left.
- **Tabs and favorites:** **Open in new tab** and **Add to sidebar**, in the menu of a folder.
- **Dragging** moves files. From and to **Android**, it copies them.
- **Undo**, in the **Edit** menu, ends at the last **Delete forever** or restart. It doesn't bring back what you replaced.

### Folders on a server

**Connect to server**, in the sidebar:

| Server | Address |
|---|---|
| Windows, NAS | `smb://server/share` or `\\server\share` |
| SSH | `sftp://ada@server/folder` or `ssh name` |
| WebDAV | `https://server/folder` |

- **Saving** sends the file back. If it changed on the server too, both stay. If the server is gone, it's in `Downloads`.
- **Delete** there is forever.

## Terminal

<!-- picture: terminal-split.webp, a Terminal in three parts with a search, as #boxed -->

- **Side by side:** **Split right** and **Split down**, in the menu **Tab**. Drag the line between them.
- **Find**, in the menu **Edit**, searches the last 10,000 lines.
- **Links:** touch and hold, or `Ctrl` and click.

## Screenshots

**Screenshot**, in the menu of the bear. It goes to `Pictures/Screenshots`, and can be pasted. Tap the preview to open it, or drag it into an app.

## Background and quit

- **While you use another app:** Linux apps keep running, sound pauses. On an [external display](/docs/user/using-an-external-display), both go on.
- **The screen** may turn off after 10 minutes. It stays on while something plays, in calls and on external displays.
- **Android closes Local Desktop:** turn off [its process limit](/docs/user/getting-started#read-this-if-you-use-android-12-or-newer).
- **Quit** and **Restart desktop**, in the menu of the bear, close all Linux apps. Save your work first.
- **Your windows open again**, except after **Quit**. **Files** and **Terminal** only keep the folder of the tab in front.
- **Start an app with the desktop:** copy its `.desktop` file from `/usr/share/applications` to `~/.config/autostart`.

## What doesn't work

- **In Files:** changing files of the system, and archives with a password. Use the Terminal.
- **On servers:** Linux apps only get files that you open from **Files**. Folders with symlinks can't go there.
- **Over SSH**, saved scripts can't be run anymore, and saved links become files.
