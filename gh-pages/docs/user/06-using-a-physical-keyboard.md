---
title: Using a physical keyboard
description: Keyboard shortcuts of the desktop, your keyboard layout, and how to make Alt+Tab, the Super key and other shortcuts reach Local Desktop instead of Android.
---

A USB or Bluetooth keyboard works in Local Desktop without any setup. If the letters don't match the keys, open **Settings** > **Keyboard**, tap **Change** next to **Layout** and search for your language.

## Shortcuts

`Super` is the Windows, Search or Command key.

| Keys | What they do |
|---|---|
| `Super` | Open Applications. Type to search, then press `Enter`. |
| `Super+Tab` | Show all windows |
| `Alt+Tab` | Switch windows |
| `Super+Left`, `Super+Right` | Put the window on the left or right half |
| `Super+Up` | Maximize the window |
| `Super+Down` | Restore or minimize the window |
| `Super+D` | Show the desktop |
| `Super+Q` or `Alt+F4` | Close the window |
| `Super+E` | Open Files |
| `Super+T` or `Ctrl+Alt+T` | Open the Terminal |
| `Super+I` | Open Settings |

**Settings** > **Keyboard** shows them too.

## Alt+Tab and the Super key

Android keeps a few keys for itself: `Alt+Tab` switches between Android apps, and `Super` opens Android's app list or search. Some brands add more. To use them on the desktop, turn on Local Desktop's **keyboard service**, which gets the keys before Android does.

The first time you use a physical keyboard, Local Desktop asks **"Use Alt+Tab on the desktop?"**. Tap **Turn on**, and Android's accessibility settings open. If you tapped **Not now**, open **Settings** > **Keyboard** and tap **Set up** next to **Alt+Tab and Super key** whenever you like.

Then turn it on in Android:

1. In Android's **Settings** > **Accessibility**, tap **Downloaded apps** (on some phones, **Installed apps** or **Installed services**).

   ![Accessibility settings with Local Desktop under Downloaded apps](/img/accessibility-step-1.webp#step)

2. Tap **Local Desktop** and turn on **Use Local Desktop**.

   ![Turn on Use Local Desktop](/img/accessibility-step-2.webp#step)

3. Android shows a warning that the app will have full control of your device. Read it, then tap **Allow**.

   ![Tap Allow on the full control warning](/img/accessibility-step-3.webp#step)

4. Back in the Accessibility list, Local Desktop now shows **On**.

   ![Local Desktop shows On in Accessibility settings](/img/accessibility-step-4.webp#step)

Now switch back to Local Desktop and try `Alt+Tab`.

## Why the scary warning?

Android shows the same "full control of your device" warning for every accessibility service, whatever it does. It's the only way Android lets an app get these keys.

Local Desktop's service only gets the keys of physical keyboards, and uses them only while the desktop is on screen. It doesn't read the screen, and it doesn't save or send what you type. The volume, brightness and power keys are always left to Android. You can [read the code on GitHub](https://github.com/localdesktop/localdesktop.github.io/blob/main/src/android/java/io/github/localdesktop/KeyboardAccessibilityService.java).

## Turn it off

Open Android's **Settings** > **Accessibility** > **Downloaded apps** > **Local Desktop** and turn off **Use Local Desktop**.
