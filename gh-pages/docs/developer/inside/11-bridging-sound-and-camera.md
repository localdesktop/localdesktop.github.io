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
  -> /tmp/localdesktop-sound (a pipe: 48 kHz, stereo, 16 bit)
  -> Speaker.java -> AudioTrack
```

- **Start:** `sound.rs` starts the server when the desktop comes to the front and none runs. After a crash, leave the app and come back.
- **`auth-anonymous=1`** has to stay. PulseAudio runs in a PRoot of its own, so every app looks like a stranger. Other Android apps can't reach the socket.
- **The speaker keeps the time.** `AudioTrack.write` blocks, the pipe fills up, and the apps wait.
- **The pipe's size is the delay:** two memory pages, about 40 ms on most phones. With one page, PulseAudio only writes when it is empty.
- **Silence after each sound** pushes out short clicks. An `AudioTrack` only starts once its buffer is full.
- **PipeWire** drops samples when a pipe is full, and needs a second program, a session manager.

<!-- part: calls -->

## Testing

In the Terminal:

```sh
pactl info
timeout 1 pacat --volume=30000 /dev/urandom    # a second of noise, not too loud
```

- **`pactl info` can't connect:** the server isn't running. The [log](/docs/developer/reading-the-logs) says `PulseAudio ended`.
- **It connects, but there is no sound:** look for the tag `Speaker` in the log.

From your computer, with the [device tools](/docs/developer/running-and-debugging#device-tools):

```sh
node vscode-extension/bin/localdesktop.cjs audio_status
node vscode-extension/bin/localdesktop.cjs audio_record --seconds 5
```

## What doesn't work

- Programs that only speak PipeWire's own protocol or JACK, such as `pw-play` and EasyEffects.
- Pausing the music of other Android apps. We don't ask for the audio focus.
