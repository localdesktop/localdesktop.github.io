---
title: Bridging files and apps
description: How Linux and Android share storage, files, apps, the clipboard, drag and drop, and printers.
---

Android apps pass on links (`content://…`). Linux programs need paths.

## Adding a bridge

A bridge is something of Android that the user has to allow.

1. `bridges.rs`: a variant at the same place in `Bridge` and `Bridge::ALL`, its texts in `about()`.
2. `Bridges.java`: its permission in `permission()`, under the same name. A special access needs a case in `state()` and `ask()` instead.
3. The [manifest](/docs/developer/inside/packaging-the-app#adding-something).

**Settings** > **Phone** then lists it. To go on once the user agrees:

```rust
let open = Action::Open(OurApp::Files(Some(path)));
shared.actions.push(Action::Connect(Bridge::Files, Some(Box::new(open))));
```

A page of Android's settings is a `Door` in `DOORS`.

## Storage and cards

- **`/sdcard`, `/storage` and `/mnt/media_rw` are always bound.** Android checks every access, so a permission counts at once. Without it, Linux programs see folders with few files.
- **Apps can't list `/storage`.** So `mount` links each volume into `/run/media/USER/NAME`.
- **Sticks need the group `external_storage`.** A process only gets it when it starts: `needs_restart`.
- **Android announces only cards.** `Bridges.watch` looks for a stick 5 seconds after USB was attached.

## Share and open

`BridgeActivity` gets shares and Android's answers, because `NativeActivity` can't. `shares.rs` keeps shares until there is a desktop.

- **Other apps can start it.** What we ask for is in static fields, never in the intent. So there is one question at a time.
- **The right to read a link ends with the activity.** Open everything before `finish()`.
- **`Received` goes to Java as a pointer.** It must come back through `nativeOnOpened` exactly once.
- **Save through `pour`.** Many apps only take a file as complete when Java closes it.

## Linux files in Android

`LinuxFiles` also runs without the desktop. Pass every path through `host()`: it refuses `.proot*` and whatever leads out of `files/arch`.

## Clipboard

`Selection` in `server/data.rs` says who has it. A new format is a field of `Content` in `server/content.rs`. Fill it in `Selection::content`, offer it in `mime_types` and `bytes`.

- **From Android:** `look` reads only the types. More would show Android's "pasted" message, so `AndroidClip::read` waits for the first paste.
- **To Android:** text and HTML, a picture, or links to files.
- **After the app closes,** we keep what it copied, but no secrets.
- **The history pastes by pressing `Ctrl+V`,** in terminals `Ctrl+Shift+V`. So the Linux app keeps the focus while the panel is open.

## Drag and drop

![One drag for Linux, Files and Android](/img/inside/drag-and-drop.svg)

All of it meets in `Drag` in `server/drag.rs`.

- **In an app of ours:** while `chrome.dragged` is true, `shared.drag` has the files. Say in `action` what a drop would do, and take them once `dropped` is set. The list can be empty: a thread fills it.
- **To Android:** `hand_over` gives the drag away when the pointer leaves our window. Then only Android can cancel it.
- **From Android:** the right to read a link is only lent. So a thread opens all at once, and a job copies the files. For a Linux app they go to `~/Downloads`, and `Server::deliver` repeats the drop with their paths.

## Printing

Linux apps ask the socket of CUPS for printers. `printing.rs` answers there, with one that takes PDFs and opens Android's dialog. Our own apps call `printing::print`, which returns at once.

Try it with `lp file.pdf`. `lp` and `lpr` are scripts of ours.

## Traps

- **Android never tells that something was allowed.** `bridges::refresh` reads it again at every focus.
- **Don't trust what comes in.** A link to our own provider could make us copy a file that only we can read. A name such as `.proot...` could change who owns another file.
- **Don't export `ClipboardProvider`.** Apps may read only what they were given.
- **Apps may pass through `/mnt/media_rw`, not look at it.** So `canonical_host` in PRoot accepts "permission denied".

Clipboard, drag and drop:

- **Only the app with the focus may read the clipboard.** With the desktop on a monitor, a copy from the phone waits for that.
- **Mark our own clip** (`OURS`), or it comes back.
- **Android tells only the types before the drop,** and web pages want to see a file. `start_android_drag` offers them `file:///` until then.
- **Folders don't go to Android.** `for_android` leaves them out.

Printing:

- **Open a PDF before `PrintManager` does.** If it is damaged or locked, Android throws in our process.
- **Without `media-col-database`,** Firefox prints over its header.
- **More than one in `copies-supported`:** apps stop repeating the pages, and Android isn't told.
- **Paper sizes** are in both `printing.rs` and `Printing.java`.

## What doesn't work

- Another desktop only gets a notification of a shared file, and doesn't open it.
- Android apps can't rename or delete Linux files.
- Other formats on the clipboard are lost when their app closes. Cut files aren't in the history.
- Printing PostScript, or with our printer if `/usr/bin/cupsd` exists at the start.

## Where to look

| File in `src/android/` | What |
|---|---|
| `bridges.rs`, `Bridges.java` | Permissions, volumes, settings, name servers |
| `shares.rs`, `BridgeActivity.java`, `desktop/shell/phone.rs` | Sharing |
| `desktop/apps/files/documents.rs`, `LinuxFiles.java` | Linux files in Android |
| `desktop/android_apps.rs`, `AndroidApps.java` | Android apps in the dock and in search |
| `clipboard.rs`, `ClipboardProvider.java` | The clipboard, and drags to and from Android |
| `desktop/history.rs`, `desktop/shell/clipboard.rs` | History of the clipboard |
| `desktop/server/drag.rs`, `desktop/shell/drag.rs` | Drags |
| `printing.rs`, `Printing.java` | The printer, `lp` and `lpr`, Android's dialog |
