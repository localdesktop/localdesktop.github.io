---
title: Using other screens
description: How the desktop gets to a monitor or into a web browser, how the phone becomes its trackpad, and how to try both without extra hardware.
---

On each monitor, the desktop is in a `Presentation`, a window that Android shows on another display. For a web browser, the app makes up such a display and encodes its pictures as video.

![From the desktop to a monitor or browser](/img/inside/other-screens.svg)

## Several monitors

All screens are one area for windows and pointer, side by side. The shell draws all in one pass, which `divide` in `shell/mod.rs` cuts apart. A new picture of an app paints only its own screen (`mark_stale`).

- **A part on every screen,** like the bar: loop over `server.screens`, and make its egui `Id` from `screen.id`.
- **A new field of `Screen`:** copy it in `set_screens`, or it is lost whenever screens change.
- **Something to remember about a screen:** store it by `Screen::name`. Android gives a monitor another id each time.
- **Use a surface only inside `with_surfaces`,** and briefly. Android's main thread waits there before it takes one away.
- **Origins are multiples of 4 points.** Else, edges are blurred at 125 %.
- **Don't wait for a refresh.** Each screen has its own. With several, `FrameClock::request_after` paces the drawing with a timer.
- **`Server::screen` never fails.** For a monitor that is gone, it returns the first screen.

## The trackpad

The app's own window stays on the phone and gets the touches. `TrackpadControls.java` puts an outline and a bar with buttons above it.

- **Fingers** go [the usual way](/docs/developer/inside/handling-windows-and-input). Only `Touches::resolve` in `gestures.rs` knows that they move a cursor. They also do on the phone's own screen if the user wants, see `has_pad`.
- **The cursor** is painted by us. Android shows none there for a finger on the phone.
- **A mouse at the phone** would move a pointer on the phone. So the bar captures it, and Android only reports how far it moved.
- **Keys** arrive in the bar while it has a captured mouse or Android's keyboard. `forwardKey` passes them on.
- **In the background,** Android may stop the refreshes that pace our drawing, so the same timer runs.

## Wireless display

`src/core/wireless/` has the server and knows nothing about Android. It calls the app through the trait `WirelessCallbacks`.

| Request | Answer |
|---|---|
| `GET /` | `assets/wireless-display.html`, all that the browser needs |
| `POST /api/pair` | A token for the right PIN |
| `POST /api/offer` | Our half of the WebRTC handshake |
| `POST /api/disconnect` | Ends the session |

- **Size:** that of the browser's window, at most 3840x2160. `startEncoder` in `WirelessDisplay.java` builds display and encoder again for each new size.
- **Video:** H.264 with 3.5 to 14 Mbit/s and 60 frames per second, or 30 if it is wider than 1920 pixels.
- **Sound:** Opus with 128 kbit/s, from Android 10 on.
- **Input:** JSON over a data channel. Places go from 0 to 1, and keys by where they are (`KeyA`), so the layout is that of the desktop.

If you change it:

- **An encoder needs a picture to encode,** and a desktop at rest paints none. So a request for a key frame also sends `WirelessRedraw`.
- **Each key frame starts with the format of the video,** which the encoder tells only once. `drainVideoLoop` keeps it. Without it, a browser that joins later shows nothing.
- **Late pictures are worse than missing ones.** With 4 in the queue, all of them go, and we ask for a key frame.
- **The callbacks run on the session's thread.** Nothing is sent while one of them works.
- **Let go of everything when a session ends,** or a key stays pressed. The page also sends `blur` when it loses the focus.

## What protects it

Everyone in the network can reach the port, and who is connected controls the desktop.

- **PIN:** six random digits, new at each start. After five wrong ones in 30 seconds, that address has to wait.
- **Token:** 24 random bytes. **New PIN** makes all of them worthless.
- **QR code:** has the PIN behind a `#`, which browsers don't send. The page removes it from the address.
- **One browser at a time.** The next one that is paired takes over.
- **Not encrypted:** the page and the PIN, because nobody gives out certificates for `192.168.1.20`. Picture, sound and input are.

## Try it without hardware

Simulated monitors, each in a small window on the phone:

```sh
adb shell settings put global overlay_display_devices "'1920x1080/160;1280x800/160'"
adb shell settings delete global overlay_display_devices
```

The page and the pairing, at `http://localhost:18080`:

```sh
adb forward tcp:18080 tcp:8080
```

It has no picture: `adb` forwards TCP, and WebRTC uses UDP.

The server without a phone, with video, sound and input:

```sh
cargo test --lib
```

In the log, look for `Started H.264 encoder` and `WebRTC ICE state`. In Chrome, `chrome://webrtc-internals` shows frames, lost packets and delay.

## What doesn't work

- Apps are told 60 Hz for every screen (`describe` in `server/output.rs`).
- Another desktop gets only the first screen (`is_guest` in `desktop/mod.rs`).

## Where to look

| File | What |
|---|---|
| `src/android/external_display.rs`, `ExternalDisplay.java` | Displays that come and go |
| `src/android/desktop/server/output.rs` | Screens, and what apps are told about them |
| `TrackpadControls.java`, `src/android/desktop/gestures.rs` | The trackpad |
| `src/android/wireless_display.rs`, `WirelessDisplay.java` | Encoder, dialog, notification |
| `src/core/wireless/` | HTTP, pairing, WebRTC, input |
