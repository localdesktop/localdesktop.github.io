---
title: Using the desktop
description: Windows, touch gestures, the keyboard, Files, the Terminal and screenshots of Local Desktop on a phone, tablet or monitor.
---

This is Local Desktop's own desktop. Touch gestures are the same on [the others](/docs/user/choosing-a-desktop).

## Dock and menu bar

![An Android app, below the Linux apps](/img/dock-keep.webp#boxed)

- **Applications, and [search](/docs/user/searching):** the first button of the dock.
- **Android's apps in there:** turn on **Settings** > **Phone** > **Android apps in Applications**.
- **Open the desktop with Android's Home button:** choose Local Desktop in **Settings** > **Phone** > **Home app**. Android's apps are then always in Applications.
- **Add an app to the dock:** touch and hold it, then **Keep in dock**.
- **Sort the dock:** drag an app. With a finger, hold it first.
- **A window covers the dock:** tap the bottom edge of the screen.

![Home app, on the page Phone](/img/settings-home-app.webp#boxed)

![The menu of the symbols next to the clock](/img/keys-player.webp#boxed)

- **Menus of an app on a phone:** all in the menu with its name.
- **Volume, dark mode, notifications:** tap the symbols next to the clock.
- **Symbols of apps in the bar:** touch and hold for their menu. On a phone, several share one arrow.
- **Calendar:** tap the clock.

![Notifications, below the volume](/img/bar-notifications.webp#boxed)

![The menu of Files on a phone](/img/bar-app-menu.webp#boxed)

![The calendar, and symbols of two apps](/img/tools-calendar.webp#boxed)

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

![The menu Window](/img/windows-menu.webp#boxed)

## Several desktops

<Clip src="/img/monitors-desktops.mp4">

![Two halves, and a second desktop](/img/monitors-desktops.webp)

</Clip>

- **Another desktop:** the plus in **All windows**.
- **Move a window:** in **All windows**, drag it onto the plus or a desktop. Or use **Move to**, in the menu **Window**.
- **Close a desktop:** its windows go to the one next to it.

## Files on the desktop

![A folder on the desktop](/img/desktop-folder.webp#step)

Choose a folder in **Settings** > **General** > **Desktop folder**, or **Show on the desktop** in the menu of a folder.

![The menu of a folder](/img/files-folder-menu.webp#boxed)

- **Add an app:** **Add to desktop**, in its menu in **Applications**.
- **Sort by**, in the menu of an empty spot, changes the order. You can't move icons to other places.

![Sort by, in the menu of the desktop](/img/desktop-menu.webp#boxed)

## Touch gestures

| Gesture | Does |
|---|---|
| Tap | Left click |
| Tap twice | Double click, select a word |
| Touch and hold | Right click. On text, it selects the word first |
| Tap with two fingers | Right click |
| Tap with three fingers | Middle click |
| Slide | Scroll |
| Touch and hold, then slide | Drag, select text |
| Pinch | Zoom, in apps that can do it |
| Android's back gesture | Close a menu |

**A cursor for small things:** tap the symbols next to the clock, then **Trackpad**. The screen then works like [the trackpad for a monitor](/docs/user/using-an-external-display#trackpad-gestures).

![The trackpad is on](/img/desktop-trackpad.webp#boxed)

## Android's keyboard

![The Terminal with its extra keys](/img/phone-terminal.webp#step)

- **It doesn't open:** tap the symbols next to the clock, then **Keyboard**.
- **`Ctrl+C` in the Terminal:** tap **Ctrl**, then `c`.

With a real keyboard, there are [shortcuts](/docs/user/using-a-physical-keyboard).

## Files

![Files with two tabs](/img/files-tabs.webp#boxed)

- **Sidebar on a phone:** the button at the top left.
- **Tabs and favorites:** **Open in new tab** and **Add to sidebar**, in the menu of a folder.
- **Dragging** moves files. From and to **Android**, it copies them.
- **Undo**, in the **Edit** menu, ends at the last **Delete forever** or restart. It doesn't bring back what you replaced.
- **Back, up, next tab:** the menu **Go**, with their keys.
- **Size, owner, permissions:** **Properties**, in the menu of a file.
- **ZIP files:** **Compress**, in the same menu. For an archive, it is **Extract**.

![The sidebar on a phone](/img/files-sidebar.webp#step)

![Undo, in the Edit menu](/img/files-undo.webp#boxed)

![The menu Go](/img/files-go.webp#boxed)

![Properties of a folder](/img/files-properties.webp#boxed)

![Two files become a ZIP file](/img/files-compress.webp#boxed)

![A file with this name is there](/img/files-exists.webp#boxed)

![Files in the trash](/img/files-trash.webp#boxed)

### Folders on a server

![Two servers in the sidebar](/img/files-server.webp#boxed)

![Connecting to a server](/img/files-connect.webp#boxed)

**Connect to server**, in the sidebar:

| Server | Address |
|---|---|
| Windows, NAS | `smb://server/share` or `\\server\share` |
| SSH | `sftp://ada@server/folder` or `ssh name` |
| WebDAV | `https://server/folder` |

- **Saving** sends the file back. If it changed on the server too, both stay. If the server is gone, it's in `Downloads`.
- **Delete** there is forever.

## Terminal

![A Terminal in three parts](/img/terminal-split.webp#boxed)

- **Side by side:** **Split right** and **Split down**, in the menu **Tab** or with a right click. Drag the line between them.
- **Find**, in the menu **Edit**, searches the last 10,000 lines.
- **Links:** touch and hold, or `Ctrl` and click.
- **Closing** asks first if a program still runs.

![A right click in the Terminal](/img/terminal-menu.webp#boxed)

![Find, in the Terminal](/img/terminal-find.webp#step)

![Vim still runs](/img/terminal-close.webp#boxed)

## Screenshots

![Screenshot, in the menu of the bear](/img/tools-screenshot.webp#step)

**Screenshot**, in the menu of the bear. It goes to `Pictures/Screenshots`, and can be pasted. Tap the preview to open it, or drag it into an app.

![The preview](/img/tools-preview.webp#boxed)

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
