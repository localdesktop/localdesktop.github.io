---
title: Bridging files and apps
description: How Linux and Android share storage, files, apps, the clipboard, drag and drop, and printers.
---

Android apps pass on links (`content://…`). Linux programs need paths.

<!-- part: bridges -->

<!-- part: clipboard -->

## Drag and drop

![One drag for Linux, Files and Android](/img/inside/drag-and-drop.svg)

All of it meets in `Drag` in `server/drag.rs`.

- **In an app of ours:** while `chrome.dragged` is true, `shared.drag` has the files. Say in `action` what a drop would do, and take them once `dropped` is set. The list can be empty: a thread fills it.
- **To Android:** `hand_over` gives the drag away when the pointer leaves our window. Then only Android can cancel it.
- **From Android:** the right to read a link is only lent. So a thread opens all at once, and a job copies the files. For a Linux app they go to `~/Downloads`, and `Server::deliver` repeats the drop with their paths.

<!-- part: paper -->

## Traps

- **Android tells only the types before the drop,** and web pages want to see a file. `start_android_drag` offers them `file:///` until then.
- **Don't trust what comes in.** A link to our own provider could make us copy a file that only we can read. A name such as `.proot...` could change who owns another file.
- **Don't export `ClipboardProvider`.** Apps may read only what they were given.
- **Folders don't go to Android.** `for_android` leaves them out.
