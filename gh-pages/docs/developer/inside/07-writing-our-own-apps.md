---
title: Writing our own apps
description: Why Files, Terminal and Settings are part of Local Desktop and not Linux programs, how they work, how drag and drop connects them with Linux and Android, and how to add an app.
---

Files, Terminal and Settings look like any other window on the desktop, but they aren't Linux programs. They are Rust code in `src/android/desktop/apps/`, in the same process as the window manager, and painted with egui like [the shell](/docs/developer/inside/building-the-shell). What that gives us:

- **They open at once.** There is no program to start in PRoot, and no first picture to wait for.
- **They reach Android.** Files opens Android's share sheet, and the Terminal puts more keys on top of Android's keyboard. A Linux program can do neither.
- **They share our state.** A switch in Settings changes a field, and the dock follows.
- **Files and Settings don't need a running Linux.** They still open when its session fails.

And what it costs:

- **A panic ends everything**, with all Linux apps that are open.
- **They run on the thread of the [main loop](/docs/developer/inside/starting-up#the-main-loop).** If one waits for a slow disk, all windows freeze.
- **What GTK or Qt bring is missing.** File types, the trash and "Open with" are our own code.

So write an app here only if it needs those advantages. For a calculator, a package of Arch is better.

## What an app is

An app is a struct with this trait, from `apps/mod.rs`:

```rust
pub trait App {
    /// Draw all of the window's content, and react to the user.
    fn ui(&mut self, ui: &mut Ui, shared: &mut Shared, chrome: Chrome);

    fn title(&self) -> String;

    /// Of its window and the title bar. Without one it has a toolbar instead of a title bar.
    fn color(&self) -> Option<Color32> {
        None
    }

    /// Its menus at the top of the screen.
    fn menus(&self, _shared: &Shared) -> Vec<Menu> {
        Vec::new()
    }

    /// Its window can close.
    fn is_done(&self) -> bool {
        false
    }

    /// Of a new window's content.
    fn size(&self) -> Vec2 {
        vec2(920.0, 600.0)
    }
}
```

Each pass of egui calls `ui`, which paints everything and asks right there what was clicked. What has to last is in the struct.

The window around it, in `shell/frame.rs`, treats a Linux app and one of ours alike: moving, snapping, animation, overview and dock are done for you. The Terminal is dark in both themes, so it returns a `color`, and gets a title bar in it. The other two have none. Their window has the color of the theme, and its top 52 points move it wherever the app put nothing.

`Shared` is [the state of the shell](/docs/developer/inside/building-the-shell#parts-that-share-a-state). `Chrome` tells what an app can't know: if it has the keys, if files are dragged over it, and how far the buttons of the window reach into its toolbar.

`menus` returns titles and keys, such as `("New tab", "Ctrl+Shift+T")`. Choosing one presses these keys, so a command is handled in one place, and one without keys does nothing.

**Nobody calls `ui` while the window can't be seen**, because it's minimized or below one that fills the screen. So put work on a thread. `title` and `is_done` are asked anyway, and read what the thread left. When it has news, it calls `ctx.request_repaint()`, or nobody sees them, since the desktop [sleeps](/docs/developer/inside/drawing-the-desktop#asleep-unless-something-happens) while nothing happens.

## Widgets and layout

Buttons, switches and rows are in `shell/widgets.rs`. `shell/layout.rs` has what Files and Settings share, a sidebar and a toolbar. The `ui` of Settings is mostly this:

```rust
let content = UiBuilder::new().max_rect(Chrome::content(ui));
let scrolled = self.page(&mut ui.new_child(content), shared);
let mut toolbar = chrome.toolbar(ui, scrolled, &mut self.sidebar);
// ... the title, and a button to go back
if let Some(mut sidebar) = chrome.sidebar(ui, &mut self.sidebar) {
    ScrollArea::vertical().show(&mut sidebar, |ui| self.pages(ui));
}
```

The order matters, because what is called later is painted on top. In a window less than 560 points wide, as on a phone, the sidebar waits behind a button and then comes over everything else, so it has to be last. For a dialog, `chrome.cover` dims the window and takes its clicks.

## Files

### Linux without PRoot

A Linux program sees its files through PRoot, which stops it at each path. Files reads `files/arch` directly, and is as fast as Android. But then it has to do by itself what PRoot does for others. That is the job of `Linux` in `files/linux.rs`:

| In Linux | In Files |
|---|---|
| Symlinks start at the root of Linux | `real` follows them one by one. Android would look for the target in its own system |
| Files have an [owner and a mode](/docs/developer/inside/running-linux-programs#root-without-root), which PRoot keeps in a record next to them | `record` reads it, `may_change` obeys it, and `own` writes one for each new file. Without a record, only the home folder and those for temporary files may be changed |
| Files can have [several names](/docs/developer/inside/running-linux-programs#hard-links), which are symlinks to a hidden file | A copy gets the content, and deleting counts the names down |
| `/dev`, `/proc`, `/sys` and `~/Android` come from outside | `mounted` knows where they are |
| PRoot's own files don't show up | `is_hidden` leaves them out, and refuses their names for new files |

So a file has two paths: one in Linux, and one on Android, called `host` in the code. For a symlink, `linux.content(path)` is what it leads to, and `linux.host(path)` is the link itself. Use the first to read a file, and the second to delete or rename it.

Each open folder has a thread that reads it and then waits for changes. Here we wait on purpose, for once: a new folder gets 60 ms (`PATIENCE`) before the window is painted without it. Nobody feels that, but an empty window in between is seen.

### Jobs

Whatever may take a while is a `Task`, and `Job::start` runs it on its own thread. One runs at a time in each window, and the others wait. Only a new folder, a new empty file and a new name are made at once, without a thread.

- **Progress** is two numbers that the thread counts up and the window reads. Each file counts 4096 bytes more than it has, so that many small ones move the bar too. The bar only appears after 0.4 seconds.
- **Conflicts.** If a name is taken, the thread sends `News::Conflict` and waits for an answer. To replace a file, `make` renames the old one, and deletes it when the new one is complete.
- **Nothing stays half copied.** `whole` deletes what a failed or canceled copy left behind.
- **Closing the window doesn't stop the copy that is running.** It leaves out a file whose conflict nobody can answer anymore. Tasks that were still waiting are forgotten.

The trash is the folder that the freedesktop.org standard names, `~/.local/share/Trash`, so Linux file managers show the same one. Archives are packed and unpacked by `bsdtar`, in a PRoot of its own.

### Pictures, and what opens a file

`thumbnails.rs` makes small pictures on one thread. Each pass replaces the list of what is wanted with what is on the screen, so photos that you only scroll past are never read.

`types.rs` finds the type of a file by its name, in the list that Linux has for that (`/usr/share/mime/globs2`). A file with an unknown name is text if its first 1024 bytes contain no zero. Then the defaults in the files called `mimeapps.list` count, the user's own first, and after that any app whose `.desktop` file has the type or a more general one: a script is also plain text. If there is none, Files asks.

## Drag and drop

Files can come from a Linux app, from our own app Files or from an Android app, and go to any of them. Text goes between Linux apps, and between them and Android. The three speak different languages: [Wayland's offers](/docs/developer/wayland/sharing-between-apps#drag-and-drop), function calls, and Android's `DragEvent`. So all of them meet in one struct, `Drag` in `server/drag.rs`:

![A Linux app, Files or an Android app starts a drag. All become one Drag, held by the pointer, by Android or by nobody. From there a Linux app gets an offer, Files finds the files in shared.drag, and an Android app gets links.](/img/inside/drag-and-drop.svg)

What is dragged is a `Selection`, like the clipboard. Everything else depends on who holds it:

```rust
enum Hand {
    Pointer,
    Android,
    /// It was let go of. Whoever it is over still has to take it.
    Nobody,
}
```

As long as somebody holds it, `drag_over` tells whoever is below. While the pointer holds it, we paint the picture. While Android does, Android paints, and only Android can cancel.

An app of ours sees `chrome.dragged` and finds the files in `shared.drag`. It answers in `action` what it would do with them, and takes them once `dropped` is set. Files moves them within the same storage, copies them otherwise, and always copies with Ctrl. The list of files may still be empty: a thread reads it from the other app, which could hang.

### Over the edge of the window

In split screen, another Android app is next to ours. When the pointer leaves our window, `hand_over` gives the drag to Android, which goes on with it while the finger is still down. Our `Drag` stays, only in another hand. If it comes back, we still know its source, and it ends like any other.

In the other direction, Android tells only the types until the user lets go. But web pages show where to drop something only if they see a file. So `start_android_drag` offers them a list with nothing but `file:///` in it.

### Why files from Android are copied first

Android passes on links (`content://…`), not paths. Linux programs can't open those, the file may still be in a cloud, and the right to read it is only lent to us. A Linux app needs a path that stays.

So a Java thread opens all links right away and hands us the open files, and an ordinary job copies them. If you dropped them on Files, they go to that folder. For a Linux app they go to `~/Downloads`, and then `Server::deliver` repeats the drop at the same place, now with paths. The app can't tell the difference.

### What other apps can read

- **Only what you copy, drop or share.** `ClipboardProvider` isn't exported. An app that gets a link can read that one file, with its name and size, and can't write to it. Folders are never passed on.
- **What comes in isn't trusted.** A link to our own provider is ignored. Otherwise an app could make us copy a file that only we can read, perhaps to a place where it can read it too. Of a file's name only the last part counts, and one of PRoot's becomes `File`, or an app could plant a record that changes who owns another file.

## Terminal

A terminal has three parts, and only one of them isn't ours.

**The pseudo terminal** (`pty.rs`) is a pair of devices: what a program writes to one end, we read at the other. We open our end on Android's side, and the shell finds the other as `/dev/pts/3` or so, since `/dev` is the same in Linux. It has to be [started from the session](/docs/developer/inside/running-linux-programs#several-proots-at-once), so it isn't our child, and nobody tells us when it ends. The device doesn't either, because programs in the background keep it open. So the command that started the shell ends by setting a window title, `/dev/pts/3 ended with 0`, and `Listener` understands it.

**The escape sequences**, with which programs set colors and move the cursor, are read by the crate `alacritty_terminal`. There are too many to do that ourselves. It keeps the result as a grid of cells, with the history and what is selected.

**Keys and painting** are ours again. Three things keep them cheap:

- After new output, the thread asks for one repaint, and not again until the terminal was painted (`unseen`). So a program that prints without end can't pile up work, and a hidden terminal paints nothing.
- `Cells::paint` goes over all visible lines, but each is one text for egui, which keeps the layout of a text that was there in the last pass. So only lines that changed are laid out again.
- A shell writes its prompt again whenever the size changes, so `resize` waits until the window has kept its size for a pass.

Lines and blocks that touch their neighbors come from `boxes.rs`, because those of a font leave gaps.

Android's keyboard has no Esc, Tab, Ctrl or arrows. `extra_keys` paints twelve such keys above it, and Ctrl and Alt stay on for the next key. The strip isn't part of the window, so that [the window keeps its size](/docs/developer/inside/handling-windows-and-input#making-room-for-the-keyboard).

## A small app of your own

As an example, let's add an app that tells how much room your files take. Counting takes a while, so it needs a thread.

**1. The app**, in `apps/storage.rs`:

```rust
//! Tells how much room the user's files take.

use std::{
    sync::{Arc, OnceLock},
    thread,
};

use egui::{vec2, Align2, Context, Ui, Vec2};

use super::{
    files::{weigh, words},
    App,
};
use crate::android::{
    desktop::shell::{layout::Chrome, theme, widgets, Shared},
    proot::account,
};

pub struct Storage {
    /// In bytes, once a thread has counted them.
    size: Arc<OnceLock<u64>>,
}

impl Storage {
    pub fn new(ctx: &Context) -> Option<Self> {
        let home = account::current()?.home_dir();
        let size = Arc::new(OnceLock::new());
        let (known, ctx) = (size.clone(), ctx.clone());
        thread::spawn(move || {
            let mut all = 0;
            weigh(&home, &mut |_, size| {
                all += size;
                // Until the window is closed.
                Arc::strong_count(&known) > 1
            });
            let _ = known.set(all);
            ctx.request_repaint();
        });
        Some(Self { size })
    }
}

impl App for Storage {
    fn ui(&mut self, ui: &mut Ui, _: &mut Shared, _: Chrome) {
        let text = match self.size.get() {
            Some(bytes) => format!("Your files take {}", words::size(*bytes)),
            None => "Counting...".into(),
        };
        let color = theme::palette(ui.visuals()).text;
        widgets::text(ui, ui.max_rect(), Align2::CENTER_CENTER, text, theme::font(), color);
    }

    fn title(&self) -> String {
        "Storage".into()
    }

    fn size(&self) -> Vec2 {
        vec2(360.0, 240.0)
    }
}
```

`weigh` belongs to Files and knows PRoot's records and hard links. To reach it, write `pub use self::jobs::{weigh, Job, News};` in `apps/files/mod.rs`.

**2. Its name**, in `apps/mod.rs`. Add `mod storage;`, a variant `Storage` to `OurApp`, and a line in each of its two methods:

```rust
Self::Storage => "storage",
```

```rust
Self::Storage => Rc::new(RefCell::new(storage::Storage::new(ctx)?)),
```

**3. The launcher**, in `entries.rs`. The first line goes next to the other three in `Entries::load`, with words to find it by. The second goes into `Entry::start`, above the last one:

```rust
Entry::ours("storage", "Storage", "Disk;Space", ""),
```

```rust
(None, "storage") => Action::Open(OurApp::Storage),
```

If you forget the second, your app opens a Terminal.

**4. The icon**, in `OURS` in `pictures.rs`: the same name, the two colors of its tile, and an SVG drawing in a square of 64 units. The type of `OURS` says how many there are, so count one up. Without a tile of its own, the app shows its first letter.

Now `cargo apk run`, and look for "Storage" in the launcher. Close it while it still counts, open two at once, and try it in both themes and [on a small screen](/docs/developer/inside/handling-windows-and-input#traps).

## Traps

- **A gray button must still take its clicks**, or the window below gets them and moves. See `button` in `files/bars.rs`.
- **Act after painting.** If a click changes the folder in the middle of a pass, an empty window may flash. Files keeps the command in `asked` and runs it at the end.
- **New files need an owner.** Call `linux.own` for each one that you make in Linux. Without a record, it belongs to whoever asks.
- **A copied file stays in Files.** Copy and paste of files doesn't use the clipboard, so it only works between its own windows. Dragging works everywhere.

## Where to look

| File in `src/android/desktop/` | What |
|---|---|
| `apps/mod.rs` | The trait `App`, and the list of our apps |
| `shell/frame.rs`, `shell/layout.rs`, `shell/widgets.rs` | The window around an app, sidebar and toolbar, widgets |
| `apps/files/linux.rs` | Paths, links, owners |
| `apps/files/jobs.rs`, `apps/files/folder.rs` | What changes files, and what watches them |
| `apps/files/types.rs`, `apps/files/thumbnails.rs` | Types and the apps for them, small pictures |
| `server/drag.rs`, `shell/drag.rs` | The drag, and what arrives from Android |
| `../clipboard.rs`, `../java/.../ClipboardProvider.java` | The way to Android and back |
| `apps/terminal/` | `pty.rs`, `paint.rs`, `boxes.rs`, `keys.rs` |
| `apps/settings.rs` | The simplest of the three, and the best one to read first |
