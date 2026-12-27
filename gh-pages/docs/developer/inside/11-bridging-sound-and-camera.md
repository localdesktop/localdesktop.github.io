---
title: Bridging sound and camera
description: How sound, microphone, camera and screen sharing get from Android to Linux apps and back.
---

Linux apps want a sound server. Android wants samples. So PulseAudio runs in Arch Linux and writes its mix to a pipe.

## Sound

```text
Linux app (speaks PulseAudio or ALSA)
  -> /tmp/pulse/native
  -> pulseaudio, with module-pipe-sink
  -> /tmp/localdesktop-sound (a pipe: 48 kHz, stereo, float)
  -> Speaker.java -> AudioTrack
```

- **Start:** `sound.rs` starts the server when the desktop comes to the front and none runs. After a crash, leave the app and come back. If Android killed it, it starts again by itself.
- **`auth-anonymous=1`** has to stay. PulseAudio runs in a PRoot of its own, so every app looks like a stranger. Other Android apps can't reach the socket.
- **The speaker keeps the time.** `AudioTrack.write` blocks, the pipe fills up, and the apps wait.
- **The pipe's size is the delay:** 16 KB, about 40 ms. With memory pages of 16 KB it is twice that, because it needs two: with one, PulseAudio only writes when it is empty.
- **Float, although 16 bit would sound the same:** PulseAudio takes 4 KB at a time, which is then 11 ms and not 21. Chromium keeps 64 ms ready and would run dry.
- **`default-sample-rate=48000`:** Chromium plays at the default, not at the rate of the pipe.
- **Silence before a sound:** an `AudioTrack` only starts once its buffer is full, so a short click would wait for the next one.
- **PipeWire** drops samples when a pipe is full. It only runs while someone shares the screen, and without sound.

## Microphone

```text
Microphone.java (AudioRecord, without echo and noise)
  -> /tmp/localdesktop-microphone (a pipe: 48 kHz, mono, 16 bit)
  -> pulseaudio, with module-pipe-source
  -> Linux app
```

- **The pipe is full while nobody records.** Room in it means that an app does, and turns Android's microphone on. After a second without room, it goes off.
- **PulseAudio makes this pipe itself,** and fails if there is one. So `microphone.rs` deletes the old one before each start.

## Camera

Linux apps talk to `/dev/video0` with `ioctl` (V4L2). Android keeps the real devices from apps, so PRoot answers.

```text
Camera.java (CameraDevice)
  -> camera.rs: upright, cut to size, I420
  -> shared memory with two pictures, and a pipe that says which is ready
  -> proot/src/ext/camera.rs: copies it to the app
```

| To add | Change |
|---|---|
| A size | `SIZES` in `ext/camera.rs`, smallest first. Above 1920x1440, `MOST_PIXELS` in `Camera.java` too |
| A camera | `NAMES` in `camera.rs`, `find`, `CAMERAS` and `ASKED` in `Camera.java` |
| A symbol in the bar | `in_use::set(name, true)`, and its picture in `shell/in_use.rs` |

## Sharing the screen

```text
Linux app
  -> xdg-desktop-portal
  -> dbus/portal.rs: shell/share.rs asks the user, share.choice has the answer
  -> xdg-desktop-portal-wlr: takes at most 30 pictures per second from us
  -> PipeWire
  -> Linux app
```

- **Another portal:** its interface in `install` and its methods in `called`, both in `portal.rs`.
- **Another kind of picture:** a [`View`](/docs/developer/inside/building-the-shell#pictures-of-the-screen).
- **PipeWire, WirePlumber and the portal of wlroots** start with the first request (`share.sh`). They end 10 seconds after the last sharing: Chromium shares again after its own dialog.

## Testing

In the Terminal:

```sh
pactl info
timeout 1 pacat --volume=30000 /dev/urandom    # a second of noise, not too loud
timeout 5 parecord microphone.wav; paplay microphone.wav
sudo pacman -Syu --needed v4l-utils ffmpeg
v4l2-ctl -d /dev/video0 --all
ffmpeg -f v4l2 -video_size 1280x720 -i /dev/video0 -t 5 -c:v mpeg4 -q:v 5 camera.mp4
```

- **`pactl info` can't connect:** the server isn't running. The [log](/docs/developer/reading-the-logs) says `PulseAudio ended`.
- **It connects, but there is no sound:** look for the tag `Speaker` in the log.
- **The microphone is silent, or the camera gray:** the permission is missing, or no screen shows the desktop.

From your computer, with the [device tools](/docs/developer/running-and-debugging#device-tools):

```sh
node vscode-extension/bin/localdesktop.cjs audio_status
node vscode-extension/bin/localdesktop.cjs audio_record --seconds 5
```

## Traps

- **Ask with `Bridges.need`, never with `ask`.** It returns false while Android can't ask, so call it again. `ask` would open Android's settings each time once the user refused twice.
- **Apps give up after a second without a picture.** `send_grey` fills the gaps, also while Android asks.
- **Apps forget to stop.** After 3 seconds in which nobody took a picture (`PATIENCE`), camera and symbol go off.
- **One thread in PRoot serves all programs.** Convert pictures in the app, not there.
- **Android doesn't let us list `/dev`.** Apps see the folder in `files/arch` instead, where `init` puts a file for each camera.
- **Always answer a frame of the screen.** The portal waits forever for it.
- **Don't add WirePlumber's other profiles.** They open the cameras.
- **Only programs called `xdg-desktop-por` see the protocols for pictures.** Linux cuts names. To test with `grim`, copy it to that name.

## What doesn't work

- Programs that only speak PipeWire's own protocol or JACK, such as `pw-play` and EasyEffects.
- Pausing the music of other Android apps. We don't ask for the audio focus.
- USB webcams: `find` in `Camera.java` only knows front and back.
- Zoom, focus and brightness, and other rates than 30.
- A second app with the same camera. It gets `EBUSY`.
- Sharing sound with the screen.
- Menus of our own apps, in a shared window.

## Where to look

| File | What |
|---|---|
| `src/android/sound.rs`, `Speaker.java` | Sound |
| `src/android/microphone.rs`, `Microphone.java` | Microphone |
| `src/android/camera.rs`, `Camera.java` | Pictures from Android |
| `proot/src/ext/camera.rs` | What apps are told about a camera |
| `src/android/desktop/dbus/portal.rs`, `shell/share.rs` | Requests to share the screen, and the choice |
| `src/android/desktop/server/capture.rs` | Wayland protocols for pictures |
| `src/android/desktop/shell/in_use.rs` | Symbols in the bar |
