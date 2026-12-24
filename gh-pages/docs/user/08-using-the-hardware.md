---
title: Using sound, camera, printer and pen
description: Sound, microphone, camera, screen sharing, printing, the pen and the GPU in Linux apps.
---

## Sound

Linux apps play where Android plays, at the same volume. To choose another speaker or headphones: **Settings** > **Phone** > **Sound output**.

<!-- part: calls -->

<!-- part: paper -->

## GPU

Linux apps draw with the GPU on most phones with a Snapdragon chip (Adreno 600 and newer). On all others, the CPU draws: 3D is slow, the rest works.

**Which one draws?** With the GPU, this prints a name like `FD740`. `llvmpipe` is the CPU.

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

- **Apps that only work with PipeWire or JACK**, such as EasyEffects, have no sound.
- **Sound in the background** [pauses](/docs/user/using-the-desktop#background-and-quit).
