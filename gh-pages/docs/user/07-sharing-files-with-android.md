---
title: Sharing with Android
description: Use Android's files in Linux, drag and drop between both, share, copy and paste.
---

## Connect your Android files

![An SD card in Files](/img/files-sd-card.webp#boxed)

In **Files**, tap **Android**, then allow it. On [another desktop](/docs/user/choosing-a-desktop), turn on **Use Android's files in Linux** in the [settings in Android](/docs/user/changing-settings#settings-in-android).

![Android, in the sidebar of Files](/img/files-android.webp#step)

| In Android | In Linux |
|---|---|
| Internal storage | `~/Android`, or `/android` for short |
| Camera | `~/Android/DCIM/Camera` |
| Downloads | `~/Android/Download` |
| SD card, USB stick | `/run/media/USER/NAME` |

- **Keep projects in your home folder.** Android's storage has no symlinks and no Linux permissions, which Git and npm need. Programs there run, but `chmod +x` does nothing.
- **The first USB stick** may need a **Restart**, which closes your Linux apps.
- **Turn it off:** **Settings** > **Phone** > **Android files** > **Change**. Save your work first: Android then closes Local Desktop.

![A new SD card needs a restart](/img/files-restart.webp#boxed)

## Drag and drop

Put both apps next to each other, in Android's split screen.

<Clip src="/img/bridges-drag.mp4">

![A photo goes from Android into GIMP](/img/bridges-drag.webp)

</Clip>

| From | To | Result |
|---|---|---|
| Android | A folder in **Files**, or the [desktop](/docs/user/using-the-desktop#files-on-the-desktop) | It's copied there. |
| Android | A Linux app | It opens there. The copy is in `Downloads`. |
| **Files** | An Android app, such as a chat | The app gets it. |

## Share and open

![Android's share menu](/img/bridges-share.webp#step)

| To | Use |
|---|---|
| Send files or text to Linux | Share in Android, then **Local Desktop** |
| Open a file in its Linux app | Open with in Android, then **Local Desktop** |
| Pick a Linux file in an Android app | **Local Desktop**, in Android's file picker |
| Send files to an Android app | **Share**, in the menu of files |
| See a file in an Android app | **Open in Android**, in the same menu |
| Save a copy to one, such as a cloud drive | **Save to Android app**, in the same menu |
| Get files from one | **From Android apps**, behind the three dots of **Files** |
| Start one | **Applications**, below the Linux apps |

![The menu of a file](/img/files-menu.webp#boxed)

![From Android apps, behind the three dots](/img/files-from-android.webp#boxed)

![Local Desktop in Android's file picker](/img/bridges-picker.webp#boxed)

Files arrive as copies in `Downloads`. Text is ready to paste.

![A photo has arrived](/img/bridges-received.webp#boxed)

## Copy and paste

![The clipboard](/img/clipboard-history.webp#boxed)

![A picture copied in Android](/img/clipboard-android.webp#boxed)

- **Text, pictures and files** work both ways.
- **What you copied before:** **Clipboard**, in the menu of the bear. Pinned entries survive a restart.
- **What you copied in Android** is at the top there, such as **Picture from Android**.
- **Passwords** aren't kept, if the password manager marks them.

## What doesn't work

- **Folders** can't go to Android, only files.
- **Text over 512 KB and pictures over 32 MB** can't be pasted in Android.
- **Linux apps that need X11** don't take files that you drag from Android.
- **While the screen is a trackpad**, nothing can be dragged into Android apps.
- **Open in Android** can't save changes.
- **Android's file picker** can't delete or rename Linux files.
- **`Android/data` and `Android/obb`** stay closed on Android 11 and newer.
- **On another desktop**, Android apps, the clipboard's history and the menus of **Files** are missing.
