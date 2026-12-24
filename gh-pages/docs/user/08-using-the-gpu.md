---
title: Using the GPU
description: Which phones get GPU acceleration in Local Desktop, how to check that it works, and how to turn it off.
---

On devices with a Qualcomm Snapdragon chip (most Adreno 6xx and newer GPUs), Linux apps draw with the GPU. Firefox renders pages and WebGL on it, and games and 3D apps run many times faster than on the CPU.

Other devices (Mali, PowerVR, Xclipse and older Adreno GPUs) draw with the CPU instead. Everything still works, just slower for 3D. [KDE Plasma and GNOME](/docs/user/choosing-a-desktop) use the CPU on every phone.

Local Desktop finds out by itself which one your phone needs, so there's nothing to set up.

## Check that it works

```bash
sudo pacman -Syu --needed mesa-utils
eglinfo -B -p wayland | grep renderer
```

With the GPU, this prints a renderer like `zink Vulkan 1.4(Turnip Adreno (TM) 740 (MESA_TURNIP))`. `llvmpipe` means the CPU. In Firefox, `about:support` shows the same under **Graphics**.

## Turn it off

If apps draw wrongly or crash, try them without the GPU:

```bash
echo 'export LOCALDESKTOP_GPU=0' | sudo tee /etc/profile.d/gpu.sh
```

Then choose **Restart desktop** in the menu of the bear. This closes all your Linux apps, so save your work first.

To turn it on again, delete the file and restart the desktop:

```bash
sudo rm /etc/profile.d/gpu.sh
```

To turn it off for one app only, start that app like this:

```bash
env -u MESA_LOADER_DRIVER_OVERRIDE -u __EGL_VENDOR_LIBRARY_FILENAMES -u __GLX_VENDOR_LIBRARY_NAME firefox
```

## How it works

- **Vulkan** runs on [Turnip](https://docs.mesa3d.org/drivers/freedreno.html), Mesa's open-source driver for Adreno GPUs.
- **OpenGL and OpenGL ES** run on [Zink](https://docs.mesa3d.org/drivers/zink.html), which translates them to Vulkan.

Both are in `/opt/localdesktop-mesa`, next to Arch's own `mesa` package, so `sudo pacman -Syu` never overwrites them.
