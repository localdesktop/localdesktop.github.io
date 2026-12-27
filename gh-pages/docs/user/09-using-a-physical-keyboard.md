---
title: Using a physical keyboard
description: Keyboard shortcuts of the desktop, Files and the Terminal, Alt+Tab and the Super key, your keyboard layout, mouse, media keys and game controllers.
---

## Shortcuts

`Super` is the Windows, Search or Command key.

<Keys>

| Keys | Do |
|---|---|
| `Super`, `Super+Space` | [Search](/docs/user/searching) and all apps |
| `Super+Tab`, `Super+W` | All windows |
| `Alt+Tab` | Switch windows |
| ``Alt+` `` | Switch windows of the app |
| `Super+Left`, `Super+Right` | Left half, right half |
| `Super+Up` | Maximize |
| `Super+Down` | Restore or minimize |
| `Super+D`, `Super+M` | Show the desktop |
| `Super+Q`, `Alt+F4` | Close the window |
| `Super` and drag | Move the window. With the right button, resize it |
| `Super+Ctrl+Left`, `Super+Ctrl+Right` | Previous desktop, next desktop |
| `Super+Ctrl+Shift+Left`, `Super+Ctrl+Shift+Right` | The same, with the window |
| `Super+Shift+Left`, `Super+Shift+Right` | Move the window to the next monitor |
| `Super+E` | Files |
| `Super+T`, `Ctrl+Alt+T` | Terminal |
| `Super+I` | Settings |
| `Super+V` | Clipboard. `Enter` pastes, `Delete` removes, `Ctrl+P` pins |
| `Super+Shift+Space` | Next keyboard layout |
| `Print` | Screenshot of the screen |
| `Alt+Print` | Screenshot of the window |
| `Shift+Print` | Screenshot of a part: drag an area, or click a window |
| `Alt`, in the menu of an app | **Quit** becomes **Force quit** |

| In Files | Do |
|---|---|
| `Ctrl+T`, `Ctrl+W` | New tab, close it |
| `Ctrl+Tab` | Next tab |
| `Ctrl+Z`, `Ctrl+Shift+Z` | Undo, redo |
| `Ctrl+F`, or just type | Search here and in the folders below |
| `Ctrl+L` | Type a path |
| `Ctrl+H` | Hidden files |
| `Ctrl+Shift+N` | New folder |
| `F5` | Refresh |
| `Shift+Delete` | Delete forever |
| `Ctrl` while you drag | Copy instead of move |
| Middle click on a folder | Open it in a new tab |

![Ctrl+L: type a path](/img/files-path.webp#boxed)

| In the Terminal | Do |
|---|---|
| `Ctrl+Shift+T`, `Ctrl+Tab` | New tab, next tab |
| `Ctrl+Shift+D`, `Ctrl+Shift+E` | Split right, split down |
| `Ctrl+Shift+Left`, and the other arrows | Go to the split there |
| `Ctrl+Shift+W` | Close the split or the tab |
| `Ctrl+Shift+N` | New window |
| `Ctrl+Shift+F` | Find. `Enter` goes up, `Shift+Enter` down |
| `Ctrl+Shift+C`, `Ctrl+Shift+V` | Copy, paste |
| `Ctrl++`, `Ctrl+-`, `Ctrl+0` | Larger, smaller, normal text |
| `Shift+PgUp`, `Shift+PgDn` | Scroll |
| `Shift` while you drag | Select in programs that use the mouse, such as `htop` |

</Keys>

## Change shortcuts

![A shortcut waits for its new keys](/img/keys-shortcuts.webp#boxed)

In **Settings** > **Keyboard**. **Add** starts an app or a command.

![Add: an app or a command](/img/keys-add.webp#boxed)

## Alt+Tab and the Super key

![Alt+Tab goes to another window](/img/keys-switcher.webp#boxed)

Before Android 16 QPR2, Android keeps these keys for itself. To use them on the desktop, tap **Connect** in **Settings** > **Keyboard**, then turn on Local Desktop's service in Android:

![Tap Local Desktop](/img/accessibility-step-1.webp#step) ![Turn on Use Local Desktop](/img/accessibility-step-2.webp#step) ![Tap Allow](/img/accessibility-step-3.webp#step) ![It is on](/img/accessibility-step-4.webp#step)

![The question when you connect a keyboard](/img/keys-alt-tab.webp#boxed)

- **The warning** is the same for every service of this kind. Local Desktop's gets all keys you press on a physical keyboard, and uses them only on the desktop. It doesn't read the screen, and never stores or sends anything. [Its code](https://github.com/localdesktop/localdesktop.github.io/blob/main/src/android/java/io/github/localdesktop/KeyboardAccessibilityService.java) is short.
- **Volume, brightness and power keys** stay with Android.
- **Turn it off:** **Change**, in the same place in **Settings**.

Newer versions of Android give the desktop all keys, and **Settings** has no such row.

## Layout

![Adding a layout](/img/keys-layout.webp#boxed)

On Android 13 and newer, the desktop recognizes many layouts by itself. For any other: **Settings** > **Keyboard**, then **Add** next to **Layouts**. With several, the bar shows which one is on. Click it for the next.

## Mouse and media keys

![The Mouse page](/img/keys-mouse.webp#boxed)

- **Pointer speed:** in **Settings** > **Mouse**. On the phone's own screen, only Android can change that of a mouse.
- **Natural scrolling:** the page follows your fingers. There is a switch for the mouse and one for the touchpad.
- **Play, pause, next, previous:** go to the app that played last.

## Game controllers

Up to four, by Bluetooth or USB. Connect them before you start RetroArch or Firefox.

## What doesn't work

- **Chromium** doesn't find game controllers, and they don't vibrate.
- **Buttons on headphones** while another Android app is in front.
- **These shortcuts** on [another desktop](/docs/user/choosing-a-desktop).
