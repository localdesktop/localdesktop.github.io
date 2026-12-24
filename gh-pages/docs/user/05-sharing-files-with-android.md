---
title: Sharing files with Android
description: Drag files between Android and Linux apps, and give Linux access to your Android photos, downloads and documents.
---

Linux in Local Desktop lives in the app's private storage, separate from your Android files. There are three ways to bring them together:

- For text and images, just [copy and paste](/docs/user/using-the-desktop#copy-and-paste).
- For a few files, [drag them](#drag-and-drop) from one app to the other.
- To always have your Android storage in Linux, [give Local Desktop access to it](#give-local-desktop-access-to-your-files). Then you can open a photo from your camera in GIMP, or save a file from Firefox and find it in Android.

## Drag and drop

Put Local Desktop and an Android app next to each other, in split screen or with a floating window. On most phones, you start split screen in the list of recent apps: tap the icon above an app.

**From Android to Linux:** touch and hold a photo or a file in the Android app until it lifts off, then drag it over and let go:

- In a folder in **Files**, it's copied to that folder.
- On a Linux app, such as Kate or Gwenview, it opens there. The copy is in your `Downloads` folder.
- On the empty desktop, it's copied to your `Downloads` folder.

**From Linux to Android:** touch and hold a file in **Files**, drag it out of Local Desktop, and drop it on the other app, such as a chat or an email.

Without split screen, touch and hold a file in **Files** (or right click it), choose **Share**, and pick an app, as you do in Android.

What doesn't work:

- Folders can't go to Android, only files.
- Android's own Files app doesn't take files from other apps. [Give Linux access to your storage](#give-local-desktop-access-to-your-files) instead.
- Older Linux apps that need X11 don't take dragged files.

## Give Local Desktop access to your files

1. Open Android's **Settings** > **Apps** > **Special app access** > **All files access**.
2. Find **Local Desktop** in the list and tap it.
3. Turn on **Allow access to manage all files**.
4. Go back to Local Desktop, tap the bear at the top left, then **Restart desktop**. This closes your Linux apps, so save your work first.

![Local Desktop in the All files access list](/img/storage-step-1.webp#step) ![Allow access to manage all files](/img/storage-step-2.webp#step)

The names of these menus are a bit different on each brand. If you can't find them, search for "All files access" or "Manage all files" in Android's Settings.

:::info
This needs Android 11 or newer.
:::

## Find your files in Linux

Open **Files** from the dock and tap **Android** on the left. On a phone, tap the button at the top left of the window first.

![Android storage in Files](/img/storage-usage.webp#boxed)

In other apps and in the Terminal, it's the `Android` folder in your home folder: `~/Android`. Your camera photos, for example, are in `~/Android/DCIM/Camera`. The same storage is also at `/android`, which is shorter to type when an app asks for a path.

## Good to know

- Changes go both ways and happen right away. A file you save to `~/Android/Download` in Linux shows up in Android's **Downloads**, and the other way around. Only the Gallery may take a moment to show new photos.
- A script there can't be made executable. Run it with `sh script.sh`, or copy it to your Linux home folder.
- Don't keep programs or projects with thousands of small files there. Android's shared storage is much slower than your Linux home folder.

## Turn it off

Go back to **All files access**, turn off **Allow access to manage all files** for Local Desktop, and restart the desktop. **Android** is gone from Files, `~/Android` is empty, and your Android files stay where they are.
