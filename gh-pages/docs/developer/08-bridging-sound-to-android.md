---
title: Bridging sound to Android
description: How Local Desktop plays Linux sound on Android, with PulseAudio in Arch Linux writing to a pipe that the app plays through AudioTrack.
---

Linux apps want a sound server. Android wants samples. So **PulseAudio runs in Arch Linux** as an ordinary package, mixes everything, and writes the result to a named pipe in Linux' `/tmp`. The app reads that pipe and plays it.

```text
Linux app (speaks PulseAudio or ALSA)
  -> /tmp/pulse/native
  -> pulseaudio, with module-pipe-sink
  -> /tmp/localdesktop-sound (a pipe: 48 kHz, stereo, 16 bit)
  -> Speaker.java -> AudioTrack
```

There are two files:

- `src/android/sound.rs` creates the pipe and starts the server whenever the desktop comes to the front and there is none. If PulseAudio crashed, leaving the app and coming back is enough to get the sound again.
- `src/android/java/io/github/localdesktop/Speaker.java` reads 20 ms at a time and writes them to an `AudioTrack`, Android's class for playing samples. The same 20 ms go to the [wireless display](/docs/developer/inside/using-other-screens#sound) while a browser listens.

The setup installs `pulseaudio` and `pulseaudio-alsa` (in `src/android/proot/setup.rs`), which replace PipeWire's version of the same server. Apps find it through `PULSE_SERVER`, which every login shell sets.

PulseAudio gets a [PRoot of its own](/docs/developer/inside/running-linux-programs#several-proots-at-once), so it doesn't end with the session. The PRoots don't know each other's users, so to PulseAudio every app looks like a stranger, and it would refuse them all. That is what `auth-anonymous=1` is for: it accepts everybody who can open the socket. Other Android apps can't, because the socket is in our data folder.

## Who keeps the time

`AudioTrack.write` blocks until the speaker has room, so the pipe fills up, so PulseAudio waits, so the apps wait. Nothing needs a clock or a buffer of our own.

The pipe itself is small on purpose, because you hear a sound later by as much as is in it. It has two pages of memory: 8 KB on most phones, or about 40 ms. (On phones with pages of 16 KB it is four times as much.) A single page doesn't work: PulseAudio would only write once it is empty.

It also means that when the app goes to the background and stops reading, Linux sound pauses, and continues where it was when you come back. While the desktop is on an external display, or the wireless display is on, it keeps playing.

When nothing plays, PulseAudio writes nothing and the thread sleeps. Before it does, it adds a little silence: an `AudioTrack` only starts once its buffer is full, so a short click would otherwise wait for the next sound.

## Why not PipeWire?

PipeWire is what most Linux systems use today, and it can write to a pipe too (`module-pipe-tunnel`). But when the pipe is full, it pauses the stream or drops samples instead of waiting, and it needs a second program next to it, a session manager. PulseAudio is one program, and it waits.

The price: programs that only speak PipeWire's own protocol (`pw-play`, EasyEffects) or JACK have no server to talk to. Nearly every app, Firefox included, uses PulseAudio's protocol or ALSA.

## Testing

In the terminal of the desktop:

```sh
pactl info
timeout 1 pacat --volume=30000 /dev/urandom    # a second of noise, not too loud
```

If `pactl info` can't connect, the server isn't running. What the server prints is in the [logs](/docs/developer/reading-the-logs), under the tag `localdesktop::android..`, and `PulseAudio ended` says that it is gone. If the server runs and you still hear nothing, look for the tag `Speaker`, the other end of the pipe.

From your computer, `audio_status` shows whether the server runs and what Android's mixer is doing, and `audio_record` records what the phone plays (it needs scrcpy) and checks it for silence, dropouts and clipping. See [Using the maintainer tools](/docs/developer/using-the-maintainer-tools).

```sh
node vscode-extension/bin/localdesktop.cjs audio_status
node vscode-extension/bin/localdesktop.cjs audio_record --seconds 5
```

## Current limits

- Playback only. There is no microphone yet: the app doesn't ask for `RECORD_AUDIO`, and PulseAudio has no source for it.
- Linux sound mixes with that of other Android apps. We don't tell Android that we play (its *audio focus*), so music in another app goes on.
