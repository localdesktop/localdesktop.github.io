---
title: Getting started
description: Install Local Desktop on an Android phone or tablet, and keep Android 12 and newer from closing it.
---

<Setup>

## What you need

- **Android 7 or newer**, on a 64-bit ARM chip (arm64), as in nearly every phone.
- **5 GB of free storage**, and more for the apps you add.
- **Internet** during setup.

Root isn't needed. Linux lives in the app's own storage and can't change Android.

## Install

Get the APK from the [releases on GitHub](https://github.com/localdesktop/localdesktop.github.io/releases) and open it. Setup asks its questions while it downloads:

![Choose a desktop](/img/setup-desktop.webp#step) ![Create your account](/img/blog/own-desktop-setup-account.webp#step) ![Add apps](/img/applist-setup.webp#step)

- **Keep the app open.** Setup takes 10 to 30 minutes. If it was closed, open it again: it continues where it stopped.
- **Desktop:** **Local Desktop** is made for touch, and this manual describes it. You can [switch](/docs/user/choosing-a-desktop) at any time.
- **Password:** `sudo` asks for it if your phone has [no screen lock](/docs/user/changing-settings#account).
- **Apps:** they install after the desktop has opened. A notification tells when each one is ready. [More](/docs/user/installing-apps) are in the settings.

</Setup>

## Read this if you use Android 12 or newer

![Android ended the apps](/img/process-limit.webp#boxed)

Android ends your apps when there are more than 32 processes, and a browser alone takes half of them. Turn this limit off once:

- **Android 14 and newer, on most phones:** tap **Build number** in **About phone** 7 times. Then turn on **Disable child process restrictions** in **Developer options**.

  ![Tap Build number 7 times](/img/developer-options-step-1.webp#step) ![Disable child process restrictions](/img/developer-options-step-2.webp#step)

- **Phones without this switch:** use [adb](https://developer.android.com/tools/adb) on a computer.

  ```bash
  adb shell "/system/bin/device_config set_sync_disabled_for_tests persistent"
  adb shell "/system/bin/device_config put activity_manager max_phantom_processes 2147483647"
  adb shell settings put global settings_enable_monitor_phantom_procs false
  ```

  To turn the limit on again:

  ```bash
  adb shell settings delete global settings_enable_monitor_phantom_procs
  adb shell "/system/bin/device_config delete activity_manager max_phantom_processes"
  adb shell "/system/bin/device_config set_sync_disabled_for_tests none"
  ```

## What you get

![Files and Kate on the desktop](/img/desktop.webp)

- **Files**, **Terminal** and **Settings**, made for this desktop.
- **Firefox**, the same as on a PC, unless you don't want it.
- **Kate** for text, **Okular** for PDFs, **Gwenview** for pictures, **Ark** for ZIP files and other archives, and **KCalc**, a calculator.
- **Drawing with the GPU**, on [most Snapdragon phones](/docs/user/using-the-hardware#gpu).
- **This manual** as a PDF, in **Documents**.
