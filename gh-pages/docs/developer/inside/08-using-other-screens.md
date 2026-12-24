---
title: Using other screens
description: How the desktop moves to a monitor or into a web browser, how the phone becomes its trackpad, and how to try both without extra hardware.
---

The desktop can leave the phone. Plug in a monitor, and it moves there while the phone becomes a trackpad. Turn on the **wireless display**, and any web browser on the same network shows it, with sound, mouse and keyboard. What a monitor looks like to a user is in [Using an external display](/docs/user/using-an-external-display). This page is about how both work.

The trick is that both are the same thing. The compositor always draws one desktop to one Android *surface* (a queue of pictures that something shows). For a monitor, Android shows them. For a browser, a video encoder reads them, on a screen that the app made up.

![The desktop draws to a Presentation, which is either on a monitor or on a virtual display whose pictures go through a video encoder and WebRTC to a browser, which sends mouse and keys back.](/img/inside/other-screens.svg)

## A window on another screen

Android has a class for this, `Presentation`: a window of the app on a display that isn't the phone's. `ExternalDisplay.java` listens for displays that come and go, opens one with nothing but a `SurfaceView` in it, and tells Rust when the surface is ready:

```rust
pub struct ExternalSurface {
    pub window: NativeWindow,
    pub size: (i32, i32),
    pub density_dpi: i32,
    /// Time between two refreshes.
    pub frame_time: Duration,
}
```

It arrives on Android's main thread, while our loop runs on another. So it sits behind a lock, and you only reach it through `with_surface`. Android takes the surface back when `nativeSurfaceDestroyed` returns, and that waits for the same lock, so nobody draws to a surface that is gone. The other side of the bargain: don't do anything slow in `with_surface`, and never wait for Java there.

If there are several displays, a real one goes before our own virtual one, which `ExternalDisplay` recognizes by its `FLAG_PRIVATE`.

## Moving the desktop

`Desktop::on_external_display` does the move. It lets go of everything that is held, since a finger that is down on the phone can't be lifted on the monitor. Then it paints the phone black, points the renderer at the other surface, and calls `resize`. No app restarts. To Linux programs it's the same screen with a new size and scale, which they learn through the [usual events](/docs/developer/wayland/showing-a-window#sharp-on-every-screen).

The scale is worked out [as on the phone](/docs/developer/inside/drawing-the-desktop#sharp-text-at-every-size), from the density of the new display.

## The phone as a trackpad

Three windows lie on top of each other on the phone. At the bottom is the app's normal window, which gets the touches. Above it, `TrackpadControls` shows an outline that touches fall through, and a small bar with buttons. That way touches take [the same path as always](/docs/developer/inside/handling-windows-and-input), and `Touches::resolve` in `gestures.rs` only has to know that this is a trackpad now: a finger moves the cursor instead of being it.

- **We draw the cursor**, because Android has none on that display for a finger on the phone. Android's own pointer is hidden there.
- **A mouse plugged into the phone** would move a pointer on the phone. The bar of buttons captures it, so Android reports how far it moved and shows no pointer. On monitors wider than 1920 pixels we make it faster, or crossing them takes forever.
- **Keys** normally go to the app's window. But the Android keyboard and a captured mouse need a window with focus, so the bar takes it while one of them is there. Then keys arrive in the bar, and `forwardKey` passes them on.

## In the background

When the user opens another app, Android takes the phone's window away, but not the `Presentation`. `suspended()` in `app/run.rs` then leaves the renderer and the sound alone. Two things need care:

- Android may stop sending screen refreshes to an app in the background, and those pace our drawing. `FrameClock::request_after` uses a timer with the display's `frame_time` instead.
- Android ends apps in the background when it wants memory. While the wireless display is on, `WirelessDisplayService` is a *foreground service*, which shows a notification and tells Android that the user is still using us. It also keeps Wi-Fi from saving power, but only while a browser is connected.

## Making up a screen

The user turns the wireless display on in the desktop's quick settings, which also opens a dialog with the address, a PIN and a QR code. It costs little until someone watches: it's a thread that waits for connections. Once a browser is connected, `WirelessDisplay.startEncoder` builds the lower half of the picture above:

1. It opens Android's H.264 encoder and asks for its *input surface*, so pictures go from the GPU to the encoder without passing through our code.
2. It creates a `VirtualDisplay` that shows on this surface, private to the app.
3. `ExternalDisplay` sees a new display, and the desktop moves there like to any monitor.

The browser asks for the size of its window. `ClientResolution::sanitized` rounds it to what encoders accept (16 pixels in width, 8 in height, at most 3840x2160), and `startEncoder` corrects it again for the encoder of this phone. The aim is 60 frames per second up to 1920 pixels in width and 30 above, with 3.5 to 14 Mbit/s. When the browser's window changes its size, all of this is built again.

A video is mostly differences between frames, so a browser can't show anything before a **key frame**, a complete picture. One comes every two seconds, and whenever the browser asks because it lost something. Two details are easy to break:

- An encoder only encodes when it gets a picture, and a desktop at rest draws none. So each request also sends `WirelessRedraw`, and the encoder repeats the last picture after 100 ms of silence.
- The encoder describes its format only once, in a buffer of its own. `drainVideoLoop` keeps that and puts it in front of every key frame, because a browser that joins later never saw it.

## From the page to the picture

`src/core/wireless/` knows nothing about Android. It's a small HTTP server and a WebRTC session, and it talks to the app through the trait `WirelessCallbacks`. The server listens on port 8080 unless the settings say otherwise, or on any free one if that's taken:

| Request | Answer |
|---|---|
| `GET /` | The page, `assets/wireless-display.html`, in one file |
| `POST /api/pair` | A session token for the right PIN |
| `POST /api/offer` | Our half of the WebRTC handshake, for the browser's half |
| `POST /api/disconnect` | Ends the session |

**WebRTC** is what browsers use for video calls: encrypted video and sound over UDP, where a lost packet doesn't hold up the rest. We use the library `str0m`, which does the protocol and leaves the socket and the clock to us, so a session is one thread with one loop (`run_session_loop`). There's no server on the internet in between. The phone offers exactly one address, the one that the browser just reached it at, which is right even if the phone has Wi-Fi, a hotspot and mobile data.

The encoders run on other threads. They put frames in a queue and wake the loop with a byte to its own UDP socket. The queue is short on purpose, 4 frames of video and 8 packets of sound. When it's full, the oldest goes, since late pictures are worse than missing ones (key frames stay as long as possible).

The callbacks run on the session's thread, `startEncoder` included. While one of them works, nothing is sent.

## Input from the browser

The page sends small JSON messages over a WebRTC data channel, such as `{"t":"m","x":0.5,"y":0.25,"b":1}` for the mouse with its left button held. Positions go from 0 to 1, so they stay right while the size changes. Keys go by their place on the keyboard (`KeyA`) and not by their letter, and `input.rs` turns them into Linux key codes. The layout is the one from our settings. From there on, the desktop treats them like a mouse and a keyboard on a monitor.

A key that is pressed when the page loses focus would stay pressed forever. So the page sends `blur` then, and the session releases everything when it ends, for whatever reason. A browser that is silent for 20 seconds counts as gone.

## Sound

`Speaker.java` hands every 20 ms that it plays to `WirelessAudioEncoder`, which makes Opus of it at 128 kbit/s (from Android 10 on, older versions have no such encoder). The phone keeps playing too. See [Bridging sound to Android](/docs/developer/bridging-sound-to-android).

## What protects it

Everyone on the network can reach the port, and a connected browser controls the desktop. So `pairing.rs` is strict:

- The PIN has six digits from `/dev/urandom` and is new every time the server starts. After five wrong ones within 30 seconds, that device (its IP address) can't try for a while, not even with the right one. Others still can. At that rate, trying all of them from one address takes over two months.
- The right PIN gives a random token of 24 bytes, which the other two `POST` requests need. **New PIN** in the dialog ends the session and makes all tokens worthless.
- The QR code holds the PIN behind a `#` in the link. Browsers don't send that part to servers, and the page removes it from the address right away.
- One browser at a time. A new one that is paired takes over.
- Requests may have 128 KB and take 15 seconds per read, and numbers in an input message are limited to sensible values.

One thing isn't covered: the page itself comes over plain HTTP, because no one gives out certificates for `192.168.1.20`. Picture, sound and input are encrypted, but whoever can listen to the network while someone pairs can read the PIN. Don't use it on a network you don't trust.

## Try it without hardware

Android can simulate a monitor, with its size and density:

```sh
adb shell settings put global overlay_display_devices 1920x1080/240
adb shell settings delete global overlay_display_devices
```

The second screen appears in a small window on the phone, so [`screenshot`](/docs/developer/using-the-maintainer-tools) shows both. The log says `External display surface 1920x1080 at 240 dpi`.

For the wireless display, open the address from the dialog on a computer in the same network. `adb forward tcp:18080 tcp:8080` is enough to work on the page and the pairing at `http://localhost:18080`, but you'll get no picture: `adb` forwards TCP, and WebRTC uses UDP. An emulator has a network of its own, so there you'd also have to pass on the session's UDP port with `adb emu redir`, and it's a different one each time.

In the log, look for `Started H.264 encoder`, with its name, size and bitrate, and for `WebRTC ICE state`. In Chrome, `chrome://webrtc-internals` shows frames per second, lost packets and delay.

The server needs no phone at all. `cargo test --lib` starts it on your computer, pairs, and plays the browser until video, sound and input went through.

## Where to look

| File | What |
|---|---|
| `src/android/external_display.rs`, `ExternalDisplay.java` | The surface on another display, and choosing the display |
| `src/android/desktop/mod.rs` | `on_external_display`, `resize`, `idle` |
| `TrackpadControls.java`, `src/android/desktop/gestures.rs` | The phone as a trackpad |
| `src/android/wireless_display.rs`, `WirelessDisplay.java` | Encoder, dialog with PIN and QR code, notification |
| `src/core/wireless/` | HTTP, pairing, WebRTC and input, without Android |
| `assets/wireless-display.html` | Everything the browser does |

The Java files are in `src/android/java/io/github/localdesktop/`.
