---
title: Using an external display
description: Use the Linux desktop on a monitor or TV, by cable or wirelessly in a web browser, with your phone as a trackpad.
---

Put the desktop on a big screen, and your phone becomes its trackpad, like Samsung DeX. There are two ways: a [cable](#connect-a-monitor) to a monitor or TV, or [Wireless display](#wireless-display), which shows the desktop in a web browser on another device.

## Connect a monitor

You need:

- A phone that supports video output over USB-C (DisplayPort Alt Mode). Most flagship phones do, but many budget and mid-range phones don't. If your phone shows its own screen on the monitor when you plug it in, it works.
- A USB-C to HDMI cable or adapter, a USB-C dock, or a USB-C monitor. A TV with Miracast also works.
- A keyboard and a mouse are optional, but they make a big difference. A USB dock lets you plug in both, and charge the phone at the same time.

Open Local Desktop on your phone, then plug in the monitor. The desktop moves to it, and your phone says **"The desktop is on the external display. Use this screen as a trackpad."** Unplug the monitor, and the desktop comes back to the phone.

:::tip Samsung DeX
On Samsung phones, DeX may start instead. Pull down the notification shade and choose **Screen mirroring** instead of DeX, or turn off **Auto start when HDMI is connected** in the DeX settings.
:::

## Wireless display

This needs no cable and no app on the other device, only a web browser. Both devices must be in the same Wi-Fi network, or the other device uses your phone's hotspot.

1. Tap the clock on the desktop, then **Wireless display**. If Android asks to allow notifications, tap **Allow**: the notification shows the address and has a **Stop** button.
2. If the other device has a camera, scan the QR code. If not, type the address into its browser (it looks like `http://192.168.1.20:8080`), enter the **Pairing PIN** from your phone and choose **Connect**.

![The Wireless display dialog, with the QR code, the address and the PIN](/img/wireless-display.webp#step)

The desktop moves to the browser. The mouse and keyboard of that device work on the desktop, and your phone is a trackpad. The bar at the top of the page has:

- **Resolution**: choose a lower one if the picture stutters.
- **Sound**: play the sound there or not.
- **Lock mouse**: keep the mouse on the desktop, for games.
- **Fullscreen** and **Disconnect**.

To stop, tap the **Wireless display** button on the trackpad, then **Stop**. **New PIN** makes a new one, and disconnects whoever is connected.

There is also a **Wireless display** tile for Android's Quick Settings, which is the way to start it with [another desktop](/docs/user/choosing-a-desktop). To share the desktop every time it starts, turn on **Show the desktop in web browsers nearby** in the [settings in Android](/docs/user/changing-settings#settings-in-android), where you can also turn off the sound or change the port.

:::tip
Only someone with the PIN gets in. Still, stop Wireless display when you are done.
:::

## Trackpad gestures

![The phone as a trackpad, with the Rotate screen and Keyboard buttons](/img/external-display-trackpad.png#boxed)

| Gesture | Does |
|---|---|
| Slide one finger | Move the cursor |
| Tap | Left click |
| Tap with two fingers | Right click |
| Tap with three fingers | Middle click (paste on Linux) |
| Slide two fingers | Scroll |
| Touch and hold, then slide | Drag (hold the left button) |
| Touch and hold, then lift | Right click |
| Pinch | Zoom, in apps that can do it |

The bear in the top left corner shows which way is up, so you can hold the phone however you like.

Two buttons are in the top right corner:

- **Rotate screen** turns the trackpad (and the Android keyboard) a quarter turn. It's useful when the phone lies sideways on the desk.
- **Keyboard** opens the Android keyboard on the phone, and what you type goes to the desktop. It also opens by itself when you click a text field on the desktop.

![The Android keyboard on the phone, typing into the desktop on the monitor](/img/external-display-keyboard.png#boxed)

## Mouse, keyboard and touch screen monitors

- A mouse connected to the phone moves the cursor on the monitor.
- A physical keyboard types into the desktop. For `Alt+Tab` and the `Super` key, see [Using a physical keyboard](/docs/user/using-a-physical-keyboard).
- If your monitor has a touch screen, touching it clicks where you touch.

## In the background

You can switch to another app on the phone: the desktop stays on the big screen, and its sound keeps playing. Come back to Local Desktop to use the trackpad again.
