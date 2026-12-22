---
title: Bridging sound to Android
description: How Local Desktop plays Linux sound on Android, with PulseAudio in the guest writing to a pipe that the app plays through AudioTrack.
---

Linux apps want a sound server. Android wants samples. So **PulseAudio runs in the guest** as an ordinary Arch package, mixes everything, and writes the result to a named pipe in the shared `/tmp`. The app reads that pipe and plays it.

```text
guest app (PulseAudio or ALSA client)
  -> /tmp/pulse/native
  -> pulseaudio, with module-pipe-sink
  -> /tmp/localdesktop-sound (a FIFO: 48 kHz, stereo, 16-bit)
  -> Speaker.java -> AudioTrack
```

There are two files:

- `src/android/sound.rs` creates the pipe and starts the server, as root and separately from the desktop, so it works with any **Launch** command. It installs `pulseaudio` and `pulseaudio-alsa` first if they are missing (they replace `pipewire-pulse`). That happens in the background, so without a network you lose the sound and not the desktop.
- `src/android/java/io/github/localdesktop/Speaker.java` reads 20 ms at a time and writes it to an `AudioTrack`. The same 20 ms go to the Opus encoder of the [wireless display](/docs/user/using-an-external-display) while a browser listens.

## Who keeps the time

`AudioTrack.write` blocks until the speaker has room, so the pipe fills up, so PulseAudio waits, so the apps wait. Nothing needs a clock or a ring buffer. The pipe is only 8 KB (about 40 ms), because whatever is in it is latency.

It also means that when the app goes to the background and stops reading, Linux sound pauses, and continues where it was when you come back. It keeps playing while the desktop is on an external or wireless display. When nothing plays, PulseAudio writes nothing and the thread sleeps. Before it does, it adds a little silence: `AudioTrack` only starts once its buffer is full, so a short click would otherwise wait for the next sound.

## Why not PipeWire?

Up to version 4.0, the app shipped PipeWire and WirePlumber built for Android, with our own AAudio client: 45 prebuilt libraries and about 2,500 lines to do what a pipe does. PipeWire also has a pipe module (`module-pipe-tunnel`), but it pauses the stream when the pipe is full instead of waiting, and it needs a session manager next to it.

Programs that only speak PipeWire's own protocol (`pw-play`, EasyEffects) or JACK have no server to talk to. Nearly every app, Firefox included, uses PulseAudio's protocol or ALSA.

## Testing

In the Local Desktop terminal:

```sh
pactl info
paplay /usr/share/sounds/freedesktop/stereo/bell.oga
```

From your computer, `node vscode-extension/bin/localdesktop.cjs audio_status` shows whether the server runs and what Android's mixer is doing, and `audio_record --seconds 5` records the phone's output and checks it for silence, dropouts and clipping. See [Using the maintainer tools](/docs/developer/using-the-maintainer-tools).

## Current limits

- Playback only. There is no microphone yet (the app doesn't ask for `RECORD_AUDIO`).
- No Android audio focus handling yet, so Linux sound mixes with other apps.
