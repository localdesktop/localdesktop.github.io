---
title: Using sound, camera, printer and pen
description: Sound, microphone, camera, screen sharing, printing, the pen and the GPU in Linux apps.
---

## Sound

![Sound output, on the page Phone](/img/phone-settings.webp#boxed)

Linux apps play where Android plays, at the same volume. To choose another speaker or headphones: **Settings** > **Phone** > **Sound output**.

## Microphone and camera

![A call in Firefox](/img/calls-call.webp#boxed)

Android asks when an app first uses them. Until you allow it, the app gets silence and a gray picture.

![Android asks for the camera](/img/calls-permission.webp#boxed)

- **Android didn't ask, or you said no:** **Settings** > **Phone**, then **Connect** next to **Microphone** or **Camera**.
- **Who uses them?** Tap their symbol in the bar.

## Share your screen

![Sharing a window](/img/sharing-picker.webp#boxed)

In a call in Firefox or Chromium, pick a screen or a window. **Notifications** stay out of the picture. To stop, tap the screen symbol in the bar, then **Stop sharing**.

![Stop sharing, in the bar](/img/screen-sharing-stop.webp#boxed)

## Print

![Printing from Firefox](/img/paper-print.webp#boxed)

The printer **Android** opens Android's print dialog, which can also save a PDF.

- **A PDF in Files:** **Print**, in its menu.
- **Add a printer:** **Settings** > **Phone** > **Printers**.

## Pen

![Drawing in Xournal++](/img/paper-pen.webp#boxed)

- **Right click:** hold the pen's button and tap.
- **Pressure and eraser:** in apps such as Xournal++.

## GPU

Linux apps draw with the GPU on most phones with a Snapdragon chip (Adreno 600 and newer). On all others, the CPU draws: 3D is slow, the rest works.

![A 3D cube, drawn by the GPU](/img/gpu-cube.webp#step)

**Can they?** **Settings** > **About** says so, next to **Hardware acceleration**.

**Which one draws?** An app may still choose the CPU. With the GPU, this prints a name like `FD740`. `llvmpipe` is the CPU.

```bash
sudo pacman -Syu --needed mesa-utils
eglinfo -B -p wayland | grep renderer
```

**An app draws wrongly or crashes?** Try it without the GPU:

```bash
LIBGL_ALWAYS_SOFTWARE=1 firefox
```

**For all apps:** run this, then **Restart desktop**. To undo it, delete the file.

```bash
echo 'export LIBGL_ALWAYS_SOFTWARE=1' | sudo tee /etc/profile.d/gpu.sh
```

## What doesn't work

- **While you use another Android app** without a monitor, [sound pauses](/docs/user/using-the-desktop#background-and-quit), and the others in a call see gray instead of you, and the last picture of your screen.
- **Apps that only work with PipeWire or JACK**, such as EasyEffects, have no sound. The same goes for cameras.
- **USB webcams.** Apps only find **Front camera** and **Back camera**.
- **One camera in two apps** at the same time.
- **Sound of a shared screen.**
- **Copies set in Firefox's print window.** Set them in Android's dialog.
- **Landscape from some apps** is printed turned, on upright paper.
- **The printer Android** is gone once you install `cups`.
- **On [another desktop](/docs/user/choosing-a-desktop)**, there are no symbols for microphone and camera.
