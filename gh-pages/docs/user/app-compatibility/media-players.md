---
title: Media players
description: Play videos and music in Local Desktop with mpv or VLC, and how well video plays.
---

To watch a video or play music inside Local Desktop, use **mpv**. It's small, starts fast and plays almost every format.

![A video in mpv, with its controls showing](/img/mpv.webp#boxed)

## Install

```bash
sudo pacman -Syu mpv
```

## Play a file

Tap a video in **Files**, and mpv opens it. From the Terminal:

```bash
mpv ~/Videos/holiday.mp4
```

Tap the video, or move the mouse, to show the controls at the bottom. Touch and hold it (or right click) for a menu. With a keyboard:

| Key | What it does |
|---|---|
| `Space` | Pause and play |
| `←` `→` | Back and forward 5 seconds |
| `f` | Full screen |
| `9` `0` | Volume down and up |
| `q` | Quit |

To play a video from your phone's camera, give Local Desktop [access to your Android storage](/docs/user/sharing-files-with-android) first. Your videos are then in `~/Android/DCIM/Camera`.

## How well it plays

On a OnePlus Open (Snapdragon 8 Gen 2), mpv played a 720p, 30 fps H.264 video smoothly. On phones without [GPU acceleration](/docs/user/using-the-gpu), it uses more of the CPU, and high-resolution videos may stutter.

The sound pauses when you switch to another Android app, unless the desktop is on an [external display](/docs/user/using-an-external-display).

## VLC

VLC works too:

```bash
sudo pacman -Syu vlc vlc-plugins-all
```
