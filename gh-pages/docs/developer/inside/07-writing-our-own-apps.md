---
title: Writing our own apps
description: How to add an app to Local Desktop itself, and what to know before you change Files or the Terminal.
---

Files, Terminal and Settings aren't Linux programs. They are Rust code in the app's own process, painted with egui. So they open at once and reach Android, and a panic in one closes the whole desktop. An app that doesn't need Android is better off as a package of Arch.

## A small app of your own

In `src/android/desktop/apps/storage.rs`:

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

The changes in the rest of `src/android/desktop/`:

```diff
 // apps/mod.rs
+mod storage;
 pub enum OurApp {
+    Storage,
 // in id()
+            Self::Storage => "storage",
 // in start()
+            Self::Storage => Rc::new(RefCell::new(storage::Storage::new(ctx)?)),

 // apps/files/mod.rs
-    jobs::{Job, News},
+    jobs::{weigh, Job, News},

 // entries.rs, in Entry::start()
+            (None, "storage") => Action::Open(OurApp::Storage),
 // in Entries::load(): its id, name, words to find it, and file types
+            Entry::ours("storage", "Storage", "Disk;Space", ""),

 // pictures.rs: its icon, in a square of 64 units
-const OURS: [(&str, [&str; 2], &str); 4] = [
+const OURS: [(&str, [&str; 2], &str); 5] = [
+    (
+        "storage",
+        ["#7fd3a5", "#2f8f63"],
+        r##"<path d="M32 32V15a17 17 0 1 0 17 17z" fill="#fff"/>"##,
+    ),
```

After `cargo apk run`, it is in the launcher.

## What an app is

A struct with the trait `App` from `apps/mod.rs`:

| Method | What |
|---|---|
| `ui` | Paints everything, and asks right there what was clicked |
| `title`, `size` | Of the window |
| `color` | For a title bar in this color. Without one, an app has a toolbar that moves the window |
| `menus` | Titles and keys, such as `("New tab", "Ctrl+Shift+T")`. Choosing one presses the keys |
| `may_close` | False if it has to ask first |
| `is_done` | Closes the window |

`Chrome` has the toolbar, the sidebar and dialogs, `shell/widgets.rs` the buttons and switches. [`Shared`](/docs/developer/inside/building-the-shell) is the state of the shell.

## Files

It reads the files of Linux directly, so it does what [PRoot](/docs/developer/inside/running-linux-programs) does for others.

- **A path has two places on Android.** Read from `linux.content(path)`, which follows links. Rename or delete `linux.host(path)`, the link itself.
- **Call `linux.own` for each new file.** Without PRoot's record, it belongs to whoever asks.
- **A new command:** a variant of `Command`, its name and keys in `look`, the work in `act`.
- **Slow work** is a `Task` in `jobs.rs`, on a thread. Add what it made to `made`, with its `Origin`, or **Undo** can't take it back.
- **All windows share one Undo.** **Delete forever** empties it, because undoing a copy could then remove the last one.

## Terminal

The crate `alacritty_terminal` reads the escape sequences and keeps the lines. Keys, painting, tabs, splits and search are ours.

- **A new shortcut:** in `shortcut` in `terminal/mod.rs`, with Ctrl+Shift. The others belong to the shell.
- **Start programs with `session::run`.** D-Bus and X11 refuse those from another PRoot.
- **The end of a shell** is a window title, such as `/dev/pts/3 ended with 0`. The device can't tell, because programs in the background keep it open.
- **One repaint for all output** since the last one (`unseen`), or a program that prints without end piles up work.

## Traps

- **Never wait in `ui`.** All windows freeze, and hidden ones get no `ui`. Use a thread, and `ctx.request_repaint()` when it is done, or [nobody sees it](/docs/developer/inside/drawing-the-desktop).
- **Call `chrome.sidebar` last.** In windows narrower than 560 points, it covers everything else.
- **Act after painting.** A click that opens a folder in the middle of `ui` shows an empty window for a moment. Files collects such clicks in `asked`.
- **A gray button must take its clicks,** or they move the window: see `button` in `files/bars.rs`.
- **Your app opens a Terminal?** Its line in `Entry::start` is missing.

## Where to look

| File in `src/android/desktop/` | What |
|---|---|
| `apps/settings.rs` | The simplest of the three |
| `shell/frame.rs`, `layout.rs`, `widgets.rs` | Window, toolbar and sidebar, controls |
| `apps/files/linux.rs`, `folder.rs`, `jobs.rs` | Paths and owners, what is in a folder, changes |
| `apps/files/types.rs` | Types of files, and the apps for them |
| `apps/terminal/pty.rs`, `view.rs`, `paint.rs` | The shell, the pointer, the cells |
