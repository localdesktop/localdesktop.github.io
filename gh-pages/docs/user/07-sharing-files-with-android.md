---
title: Sharing with Android
description: Use Android's files in Linux, drag and drop between both, share, copy and paste.
---

<!-- part: bridges -->

## Where your Android files are

| In Android | In Linux |
|---|---|
| Internal storage | `~/Android`, or `/android` for short |
| Camera | `~/Android/DCIM/Camera` |
| Downloads | `~/Android/Download` |

**Keep projects in your home folder.** Android's storage has no symlinks and no Linux permissions, which Git and npm need. A script there only runs with `sh script.sh`.

## Drag and drop

Put both apps next to each other, in Android's split screen.

| From | To | Result |
|---|---|---|
| Android | A folder in **Files** | It's copied there. |
| Android | A Linux app | It opens there. The copy is in `Downloads`. |
| **Files** | An Android app, such as a chat | The app gets it. |

<!-- part: clipboard -->

## What doesn't work

- **Folders** can't go to Android, only files.
- **The empty desktop** doesn't take files from Android.
- **Linux apps that need X11** don't take files from Android.
