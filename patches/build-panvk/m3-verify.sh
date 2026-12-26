#!/usr/bin/env bash
# M2.3 + M3 verification script for /opt/panvk-mesa on Local Desktop Mali.
# Run in [PHONE SSH] once build-mesa-panvk.sh finishes installing /opt/panvk-mesa.
set -euo pipefail

[ -r /opt/panvk-mesa/lib/libvulkan_panfrost.so ] || { echo "Missing /opt/panvk-mesa/lib/libvulkan_panfrost.so"; exit 1; }
[ -r /opt/panvk-mesa/lib/libEGL_mesa.so.0 ] || { echo "Missing /opt/panvk-mesa/lib/libEGL_mesa.so.0"; exit 1; }

export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/1000}"
if [ -S "$XDG_RUNTIME_DIR/wayland-0" ]; then
  export WAYLAND_DISPLAY=wayland-0
elif [ -S "$XDG_RUNTIME_DIR/localdesktop" ]; then
  export WAYLAND_DISPLAY=localdesktop
fi
export DISPLAY="${DISPLAY:-:0}"

# Load our zero-copy env (NO PANVK_KBASE_TILER_IR=0, NO MESA_VK_WSI_DEBUG=sw!)
unset PANVK_KBASE_TILER_IR MESA_VK_WSI_DEBUG LIBGL_ALWAYS_SOFTWARE
source ~/panvk-build/panvk-zerocopy.env

echo "=== Environment ==="
env | grep -E '^(WAYLAND_DISPLAY|XDG_RUNTIME_DIR|VK_DRIVER_FILES|__EGL_VENDOR_LIBRARY_FILENAMES|LIBGL_DRIVERS_PATH|MESA_LOADER_DRIVER_OVERRIDE|LIBGL_KOPPER_DRI2|PANVK_)' | sort

echo
echo "=== [M2.3a] vulkaninfo --summary (verifying 1-group uAPI 1.38 shared USER_IO fix) ==="
vulkaninfo --summary 2>&1 | grep -E 'kbase:|deviceName|driverName|driverInfo|apiVersion|ERROR|timeout' | head -n 30

echo
echo "=== [M2.3b] eglinfo -B -p wayland (verifying native Wayland Zink Kopper) ==="
command -v eglinfo >/dev/null 2>&1 || sudo pacman -S --needed --noconfirm mesa-utils
eglinfo -B -p wayland 2>&1 | grep -iE 'kbase:|vendor|renderer|version|opengl|zink|llvmpipe|error' | head -n 25

echo
echo "=== [M3.1] vkmark --winsys wayland (cube, 5s, zero-copy dmabuf + CQS64 sync_file) ==="
vkmark --winsys wayland -b cube:duration=5.0 --size 400x600

echo
echo "=== [M3.2] vkmark --winsys wayland (mailbox/immediate if supported, 5s) ==="
vkmark --winsys wayland --present-mode immediate -b cube:duration=5.0 --size 400x600 || \
  vkmark --winsys wayland --present-mode mailbox -b cube:duration=5.0 --size 400x600 || true
