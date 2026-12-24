---
title: Building the shell
description: How the bar, the dock, the launcher and the notifications of Local Desktop work together, how the menus of Linux apps reach the bar, and how one accent color reaches everything.
---

The shell is everything on the desktop that isn't a window: the bar with the menus of the active app, the dock, the launcher, the overview of all windows, notifications and the wallpaper. It lives in `src/android/desktop/shell/`, and is painted together with the windows, as [Drawing the desktop](/docs/developer/inside/drawing-the-desktop) explains.

## Parts that share a state

`Shell` in `shell/mod.rs` owns the parts. `Bar`, `Dock`, `Launcher`, `Switcher` and `Notices` are plain structs that remember little, such as what was typed into the launcher. What all of them need is in `Shared`: the settings, the list of apps, and `actions`, a list of wishes. Our own apps get the same `Shared`.

egui has no widgets that stay. Each pass calls every part again, which paints itself and asks right there whether it was clicked. It doesn't act on the click, but pushes an `Action`, such as `Raise(window)` or `Open(OurApp::Settings)`, because the parts loop over the list of windows and can't change it at the same time. `Shell::act` does the work at the end of the pass.

`Shell::pass` calls the parts, and **the order of the calls matters**, since parts use what others found out in the same pass. The bar comes after the windows, for example, because it has to know whether one is below it.

### What is on top of what

| egui's `Order` | What |
|---|---|
| `Background` | The wallpaper |
| `Middle` | Windows, with their title bars and the menus that Linux apps open |
| `Foreground` | Bar, dock, launcher, overview, notifications, and our own menus |
| `Tooltip` | What is being dragged |

In the foreground, the part that appeared or was pressed last is on top. In the middle, the window manager decides, and `Shell::order` brings egui's layers into the order of its list. `Shell::measure` tells it how much room the bar and the dock take from the windows.

## The bar and the menus of apps

At the far left of the bar is our bear, with a menu for what isn't about an app, such as **Settings** and **Restart desktop**. After it comes the app in front: its name, its menus and its windows. Our own apps [return their menus](/docs/developer/inside/writing-our-own-apps) from a method. Linux apps are asked in two steps. Over Wayland the app says where the menus of a window are, because only there both sides mean the same window. What is in them goes over D-Bus, the usual way for programs on Linux to call each other.

![A Linux app tells over Wayland where its menus are, and the bar learns where to ask. The bar asks dbus/menus.rs, which gets titles, keys and states from the app, keeps them, and hears when something changed. A click goes the same way back.](/img/inside/menus-of-apps.svg)

| App | Why it tells us | Wayland | D-Bus |
|---|---|---|---|
| Qt and KDE | `QT_QPA_PLATFORMTHEME=kde` | `org_kde_kwin_appmenu` | `com.canonical.dbusmenu` |
| GTK 3 | `GTK_MODULES=appmenu-gtk-module` | the same | the same |
| Firefox | `widget.gtk.global-menu` in the settings that we write for it | the same | the same |
| LibreOffice | It sees `gtk_shell1` | `gtk_shell1` | `org.gtk.Menus` and `org.gtk.Actions` |

LibreOffice only knows `gtk_shell1`. If GTK 3 saw it too, it would announce a window before the module gets to it, and the menus would be lost. So `can_view` in `server/menus.rs` shows each app only one of the two protocols, depending on the name of its program.

Apps tell their menus, and hide their own menu bar, only while somebody on the bus has the name `com.canonical.AppMenu.Registrar`. So we take it. After that:

- **The bar never waits.** `Menus::of` returns what is known so far, and asks the app if needed. The answer arrives on the thread of D-Bus, which asks for a repaint.
- **When anything changes, we ask for everything again**, at most every 100 ms. The protocols could tell single changes, but this is less code, and our copy can't get out of step.
- **A click isn't confirmed.** An app may answer only after the dialog that it opened is closed.
- **An app that tells nothing gets the usual menus**, from `usual` in `menus.rs`. Their commands press the keys that nearly all apps know, such as Ctrl+C.

If the titles don't fit, as on a phone, all menus move into the one with the app's name.

### A D-Bus client of our own

`dbus/wire.rs` is small: one thread reads, everybody else writes through a lock, and it knows only the types that we need. If a command of LibreOffice is always gray, its type may be missing in `VARIANTS`.

The bus runs in PRoot, our process outside, with a user id from Android that the bus doesn't know. So `install` in `dbus/mod.rs` writes a rule that lets us in without a name. That is safe here, because only this app gets to the socket.

The same connection serves notifications, "show in folder" (`org.freedesktop.FileManager1`), and `io.github.localdesktop`, which opens our own apps from Linux.

## The dock, the launcher and the list of apps

Nearly every Linux app with a window installs a `.desktop` file, a short text with its name, icon and command. `entries.rs` reads them from `/usr/share/applications`, `/usr/local/share/applications` and `.local/share/applications` in the user's home. A file in a later folder replaces one with the same name. Our three apps are added in code, and `TOOLS` lists programs to leave out, mostly because they only came with a library.

**Nobody watches these folders.** `Entries::refresh` compares the times of the files when it matters: when the launcher opens, when Files opens a file, and when a window appears that belongs to no app we know.

A window only tells its *app id*. `of_window` compares it with the names of the files, then with `StartupWMClass` in them, then only the part after the last dot. If an app is in the dock twice, or with a letter in place of its icon, that failed. [`WAYLAND_DEBUG=1`](/docs/developer/wayland/reading-protocols-and-logs#listening-in) shows the id, in `set_app_id`.

`pictures.rs` looks for the icons in Linux on its own thread. Icon themes leave different margins empty, so it measures each picture and scales it until all look equally large. An app without an icon gets a tile with its first letter.

On screens less than 480 points high, or if the user wants it, the dock takes no room from windows. It moves away when one covers it, and returns when the pointer touches the lower edge.

## The overview and notifications

**All windows** shows the windows themselves, not pictures of them. `Switcher::moves` says where each one goes, and `frame.rs` paints its layer there, smaller. A video goes on playing. The panel of Alt+Tab, in the same file, waits for 140 ms, because after a brief press of the keys nothing should flash.

Notifications arrive on the D-Bus thread and go through a channel to `Notices::show`, which reads it in the next pass. At most three cards are above the windows, and the status menu keeps up to 50. A click sends the app a token first and the action second, so that it can [bring its window to the front](/docs/developer/wayland/sharing-between-apps#coming-to-the-front).

The battery, the network and the volume come from `system.rs`, again on a thread. It only asks Android when the bar is painted, at least once a minute because of the clock, or when a volume key was pressed.

## One look

Colors, fonts and corners are in `shell/theme.rs`, and buttons, switches and menu lines in `shell/widgets.rs`. Use them, and your part follows both themes without any more code.

**One accent, three shades.** The user chooses one color, but white text on a bright green can't be read. So the palette has:

| Color | What it is | For |
|---|---|---|
| `accent` | The color as it was chosen | What has no text on it, such as a switch |
| `chosen` | Darker, until white text on it is readable | The main button, the menu line below the pointer |
| `link` | Closer to the text color, until it is readable on the window | Links, symbols in a sidebar |

`readable` finds the last two by trying steps until the contrast is 4.5, as the accessibility guidelines for the web (WCAG) ask. So to change an accent, you only change one color in `ACCENTS`.

**It reaches Linux apps too.** `Settings::apply_theme` runs at the start, and when the accent, dark mode or the window buttons change:

- **GTK 3** has no accents. We write a theme that takes GTK's own and replaces the color. Its name contains the accent, because an open app loads a theme again only if the name changes.
- **GTK 4** apps follow a setting that only takes a name. That is why the names in `ACCENTS` are those of GNOME. It has no others, so a tenth accent wouldn't reach these apps. The exact shade is in `~/.config/gtk-4.0/gtk.css`. If the first line of that file isn't ours, we leave it alone.
- **KDE's apps** read a color scheme, `/etc/xdg/localdesktop/kdeglobals`, but only when they start. Only our desktop has that folder in `XDG_CONFIG_DIRS`, so KDE Plasma keeps its own colors.

**Light and dark** follow Android until the user chooses the other one. Choosing the same as Android again means following it again (`toggle_dark`).

**One font, the one of Android.** Phone makers replace it, so we ask Android for it and not for a file, and tell Linux apps to use the same. For a character that it lacks, `fallback` in `theme.rs` asks Android which font has it. So file names in Chinese or Japanese work, without fonts in our package. Only the terminal takes its font from Linux.

**Our own symbols.** `SYMBOLS` in `shell/icons.rs` has a path for each, in a square of 24 units, which is turned into pixels at exactly the size where it appears. If you need a new one, draw it the same way, so that all look like one family. The icons of our apps are in `pictures.rs`, and the blue in them is replaced by the accent.

### A bar without a ground, glass without blur

The bar has no ground of its own, so that the wallpaper reaches the edge of the screen. Its text is light in both themes, which works because the wallpaper is dark at the top. If you change `ground.rs`, keep that. Windows stay below the bar, except when they [make room for Android's keyboard](/docs/developer/inside/handling-windows-and-input#making-room-for-the-keyboard). Then light text could be on a white page, so a window that gets there sets `bar.covered`, and the bar fades to dark.

The dock looks like milky glass, but blurs nothing. For real blur, everything below it would have to be painted into a texture first and smeared in several steps, again and again while a window below changes. A phone pays for that with its battery. So the dock paints its piece of the wallpaper a second time, over whatever window is there, and a milky tint on top. The wallpaper is a soft gradient, which looks the same with and without blur.

## Settings, and where they are

`Settings` in `settings.rs` is one struct, stored as JSON in `~/.config/localdesktop.json` in Linux. Nobody has to call `save`. `Shell::draw` compares the settings before and after each pass:

```rust
if self.shared.settings != before {
    let settings = &self.shared.settings;
    settings.save();
    if settings.layout != before.layout {
        server.change_layout(&settings.layout);
    }
    self.repaint();
}
```

So a switch only has to change a field. The choice of the desktop isn't in there, but [in Android's settings](/docs/developer/inside/setting-up-linux#which-packages), which can be reached from all of them.

## Adding a setting

As an example, let the bar show the battery in percent, in three changes.

**1. The field**, in `Settings`, and `battery_percent: false` in its `Default`:

```rust
/// The bar tells how full the battery is in percent, too.
pub battery_percent: bool,
```

**2. The row**, in `general` in `apps/settings.rs`. `row` is a line with the name at the left:

```rust
widgets::row(ui, "Battery in percent", |ui| {
    widgets::switch(ui, &mut settings.battery_percent);
});
```

**3. The effect**, in `button` in `shell/status.rs`, where the text of the clock is laid out. The bar measures that text, so everything else makes room by itself:

```rust
let mut text = Date::now().time();
if let Some(percent) = state.battery.filter(|_| shared.settings.battery_percent) {
    text = format!("{percent}%  {text}");
}
let time = ui.painter().layout_no_wrap(text, theme::font(), color);
```

Now run it, turn the switch on, and look at what was saved:

```sh
cargo apk run
adb shell "run-as io.github.localdesktop sh -c 'cat files/arch/home/*/.config/localdesktop.json'"
```

Then try **Restart desktop** in the menu of the bear, both themes, a light and a dark accent, and [a small screen](/docs/developer/inside/handling-windows-and-input#traps).

If the setting has to do more than change what is painted, compare the field like `layout` above. If Linux apps should follow, add it to `look` in `Shell::draw`, which decides when `apply_theme` runs.

**An entry in the menu of the bear** is an `if` in `Shell::bear` in `shell/bar.rs`:

```rust
if widgets::menu_item(ui, "Settings") {
    self.shared.actions.push(Action::Open(OurApp::Settings));
}
```

Push an `Action`, or add a new one and handle it in `Shell::act`. For a Linux program, `Action::Run` takes a shell command.

To test notifications, run `notify-send "Title" "Text"` in the Terminal. It is in the package `libnotify`.

## Traps

- **Never change the type of a setting.** A missing field gets its default, but one value that can't be read makes the whole file invalid, and the user loses all settings. Take a new name instead.
- **What is above `Middle` gets the pointer before the windows** (`Shell::covers`), also where it is transparent. An `Area` that fills the screen takes every click, unless it has `interactable(false)`.
- **Fingers can't hover.** Nothing may only work with a mouse over it, and a button needs at least 32 points, even if its symbol is smaller.
- **The shell isn't always there.** While another desktop runs, `is_guest` is set, and there is no bar, no dock and no D-Bus service.
- **Quote what isn't yours.** Commands go to a shell, and a file may be called `a; rm b`. Use `quote` in `session.rs`.

## Where to look

| File in `src/android/desktop/` | What |
|---|---|
| `shell/mod.rs` | `Shell`, `Shared`, `Action`, the pass |
| `shell/bar.rs`, `shell/status.rs` | The bar, and the status menu at its right end |
| `shell/dock.rs`, `shell/launcher.rs`, `shell/switcher.rs` | Dock, launcher, overview and Alt+Tab |
| `shell/notices.rs`, `dbus/mod.rs` | Notifications, and what else apps ask for over D-Bus |
| `server/menus.rs`, `dbus/menus.rs`, `menus.rs` | The menus of apps |
| `entries.rs`, `pictures.rs` | The list of apps, and their icons |
| `shell/theme.rs`, `shell/widgets.rs`, `shell/icons.rs`, `shell/ground.rs` | The look |
| `settings.rs`, `apps/settings.rs` | What is stored, and the page to change it |
| `system.rs` | What Android knows: battery, network, volume, date |
