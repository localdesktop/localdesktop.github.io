---
title: Building the shell
description: How to change the bar, the dock, the menus and the settings of Local Desktop, and how its look reaches Linux apps.
---

The shell is everything that isn't a window: bar, dock, launcher, overview, notifications, wallpaper. It is painted with egui, [together with the windows](/docs/developer/inside/drawing-the-desktop).

## Parts that share a state

`Shell::pass` calls each part. It paints itself, asks right there what was clicked, and pushes an `Action`. `Shell::act` runs these at the end, because parts can't change the windows that they loop over. A line in the menu of the bear, in `Shell::bear`:

```rust
if widgets::menu_item(ui, "Settings") {
    self.shared.actions.push(Action::Open(OurApp::Settings));
}
```

- **The order of the calls matters.** The bar comes after the windows, because `bar.covered` says whether one is below it.

| egui's `Order` | What |
|---|---|
| `Background` | Wallpaper |
| `Middle` | Windows, and the menus of Linux apps |
| `Foreground` | The shell and our own menus |
| `Tooltip` | What is dragged |

## The bar and menus of apps

![How menus of Linux apps reach the bar](/img/inside/menus-of-apps.svg)

| App | Why it tells its menus |
|---|---|
| Qt, KDE | `QT_QPA_PLATFORMTHEME=kde` |
| GTK 3 | `GTK_MODULES=appmenu-gtk-module` |
| Firefox | `widget.gtk.global-menu` in its settings |
| LibreOffice | It sees `gtk_shell1` |
| Others | They don't. `usual` in `menus.rs` presses keys such as Ctrl+C |

- **Show an app only one protocol** (`can_view` in `server/menus.rs`). LibreOffice only knows `gtk_shell1`, and GTK 3 loses its menus if it sees that too.
- **Somebody must own `com.canonical.AppMenu.Registrar`** on D-Bus, or no app tells anything. We do.
- **A command of LibreOffice is always gray?** Its type is missing in `VARIANTS` in `dbus/wire.rs`.

<!-- part: tools -->

## One look for all apps

With the colors of `shell/theme.rs`, the controls of `shell/widgets.rs` and the symbols of `shell/icons.rs`, a part follows dark mode and accent by itself.

The accent has three shades, the last two with a contrast of 4.5:

- **`accent`:** where no text is on it.
- **`chosen`:** below white text.
- **`link`:** for text and symbols on the window.

`Settings::apply_theme` tells Linux apps:

| Apps | How | Limit |
|---|---|---|
| GTK 3 | A theme of its own for each accent | Open apps only load it again if its name changes |
| GTK 4 | GNOME's name of the accent, the shade in `~/.config/gtk-4.0/gtk.css` | The names in `ACCENTS` must be GNOME's. A file without our first line stays as it is |
| KDE | `/etc/xdg/localdesktop/kdeglobals` | Read only when an app starts |

## Adding a setting

This one shows the battery in percent next to the clock.

**1.** A field in `Settings` in `settings.rs`, and `battery_percent: false` in its `Default`:

```rust
/// How full the battery is, next to the clock.
pub battery_percent: bool,
```

**2.** A row in `general` in `apps/settings.rs`:

```rust
widgets::row(ui, "Battery percentage", |ui| {
    widgets::switch(ui, &mut settings.battery_percent);
});
```

**3.** What it does, in `button` in `shell/status.rs`:

```rust
let mut time = Date::now().time();
if let (true, Some(percent)) = (shared.settings.battery_percent, state.battery) {
    time = format!("{percent}%  {time}");
}
let time = ui.painter().layout_no_wrap(time, theme::font(), color);
```

It is saved whenever it changes:

```sh
adb shell "run-as io.github.localdesktop sh -c 'cat files/arch/home/*/.config/localdesktop.json'"
```

- **More than painting:** compare it with `before` in `Shell::draw`, as `layout()` does.
- **For Linux apps:** add it to `look` there, so that `apply_theme` runs.

## Traps

- **Never change the type of a setting.** One value that can't be read resets all of them. Take a new name.
- **An `Area` over the whole screen takes every click,** even where it is transparent, unless it has `interactable(false)`.
- **Fingers can't hover, and need 32 points.**
- **While another desktop runs, there is no shell** and no D-Bus service (`is_guest`).
- **Quote names of files** with `quote` from `session.rs`. `Action::Run` is a shell command.
- **An app is in the dock twice, or without its icon?** Its app id fits no `.desktop` file (`Entries::of_window`). [`WAYLAND_DEBUG=1`](/docs/developer/wayland/reading-protocols-and-logs#listening-in) shows the id.

## Where to look

| File in `src/android/desktop/` | What |
|---|---|
| `shell/mod.rs` | `Shell`, `Shared`, `Action`, the pass |
| `shell/bar.rs`, `status.rs`, `dock.rs`, `launcher.rs`, `switcher.rs`, `notices.rs` | One part each |
| `server/menus.rs`, `dbus/menus.rs`, `menus.rs` | Menus of apps |
| `entries.rs`, `pictures.rs` | List of apps, icons |
| `settings.rs`, `apps/settings.rs` | What is stored, and its page |
