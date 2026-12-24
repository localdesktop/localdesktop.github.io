---
title: GIMP
description: Install GIMP in Local Desktop, open photos from your phone's camera, and use it comfortably with a mouse, a pen or touch.
---

GIMP works great on Local Desktop. It's the full desktop version, with layers, masks, curves, plug-ins and support for every common image format, on your phone or tablet.

![A picture in GIMP, with GIMP's menus at the top of the screen](/img/gimp.webp#boxed)

## Install

```bash
sudo pacman -Syu gimp
```

Then open it from **Applications**, where it's called **GNU Image Manipulation Program**. Typing `gimp` finds it.

The first start can take half a minute, because GIMP looks for fonts and plug-ins. It's faster after that.

## Open photos from your phone

Give Local Desktop [access to your Android storage](/docs/user/sharing-files-with-android) first. Then open **Files**, tap **Android**, and go to `DCIM/Camera`. Touch and hold a photo, then choose **Open with** and GIMP.

Or in GIMP, choose **File** > **Open**, press `Ctrl+L` and type `/android/DCIM/Camera/`. Screenshots are usually in `/android/Pictures/Screenshots/` or `/android/DCIM/Screenshots/`, depending on the phone.

To save your work back to the phone, use **File** > **Export As** and choose a folder under `/android`, such as `/android/Pictures`. **Save** writes GIMP's own `.xcf` format, which keeps your layers, but only GIMP can open it.

## Tips

- **The menus are at the top of the screen**, in the menu bar. On a phone, tap the name of the app there.
- **Use a mouse or a pen.** GIMP has a lot of small buttons. A Bluetooth mouse, or a stylus on a tablet, makes it much more comfortable than a finger.
- **Use a big screen.** On an [external display](/docs/user/using-an-external-display), GIMP feels like it does on a PC.
- **Hide the panels** with `Tab` to get more room for the image, and press `Tab` again to bring them back.
- **Big images** use a lot of memory. If GIMP or Local Desktop closes while you edit a very large photo, scale it down first with **Image** > **Scale Image**.
