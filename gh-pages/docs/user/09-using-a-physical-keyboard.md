---
title: Using a physical keyboard
description: Keyboard shortcuts of the desktop, Alt+Tab and the Super key, your keyboard layout, mouse and media keys.
---

## Shortcuts

`Super` is the Windows, Search or Command key.

<Keys>

| Keys | Do |
|---|---|
| `Super` | Applications |
| `Super+Tab` | All windows |
| `Alt+Tab` | Switch windows |
| `Super+Left`, `Super+Right` | Left half, right half |
| `Super+Up` | Maximize |
| `Super+Down` | Restore or minimize |
| `Super+D` | Show the desktop |
| `Super+Q`, `Alt+F4` | Close the window |
| `Super+E` | Files |
| `Super+T`, `Ctrl+Alt+T` | Terminal |
| `Super+I` | Settings |

</Keys>

<!-- part: monitors -->

<!-- part: files -->

<!-- part: terminal -->

<!-- part: clipboard -->

<!-- part: search -->

## Alt+Tab and the Super key

Before Android 16 QPR2, Android keeps these keys for itself. To use them on the desktop, tap **Connect** in **Settings** > **Keyboard**, then turn on Local Desktop's service in Android:

![Tap Local Desktop](/img/accessibility-step-1.webp#step) ![Turn on Use Local Desktop](/img/accessibility-step-2.webp#step) ![Tap Allow](/img/accessibility-step-3.webp#step) ![It is on](/img/accessibility-step-4.webp#step)

- **The warning** is the same for every service of this kind. Local Desktop's gets all keys you press on a physical keyboard, and uses them only on the desktop. It doesn't read the screen, and never stores or sends anything. [Its code](https://github.com/localdesktop/localdesktop.github.io/blob/main/src/android/java/io/github/localdesktop/KeyboardAccessibilityService.java) is short.
- **Volume, brightness and power keys** stay with Android.
- **Turn it off:** **Change**, in the same place in **Settings**.

Newer versions of Android give the desktop all keys, and **Settings** has no such row.

## Layout

On Android 13 and newer, the desktop recognizes many layouts by itself. For any other: **Settings** > **Keyboard** > **Layout** > **Change**.

## Mouse and media keys

<!-- part: tools -->
