#!/usr/bin/env bash
# Written by Local Desktop (Mali GPU installer)
# Installs Mesa 27 build dependencies and builds/installs patched panvk-kbase + Zink
# into /opt/panvk-mesa using the patches bundled with Local Desktop.
set -euo pipefail

FORCE=0
for arg in "$@"; do
  case "$arg" in
    -f|--force) FORCE=1 ;;
    -h|--help)
      echo "Usage: $(basename "$0") [--force]"
      echo "Installs Mesa build dependencies and builds /opt/panvk-mesa for Mali GPU acceleration."
      exit 0
      ;;
    *) echo "Unknown option: $arg" >&2; exit 2 ;;
  esac
done

finish() {
  local rc=$?
  echo
  if [ "$rc" -eq 0 ]; then
    echo "================================================================"
    echo "Mali GPU driver installed to /opt/panvk-mesa."
    echo "Close and restart Local Desktop for GPU acceleration to take effect."
    echo "================================================================"
  else
    echo "================================================================"
    echo "Mali GPU installation failed (exit code $rc)."
    echo "================================================================"
  fi
  if [ -t 0 ]; then
    read -rp "Press Enter to close..." _ || true
  fi
}
trap finish EXIT

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
if [ -x /usr/local/share/localdesktop-panvk/build-mesa-panvk.sh ]; then
  PANVK_DIR="/usr/local/share/localdesktop-panvk"
elif [ -f "$SCRIPT_DIR/build-mesa-panvk.sh" ]; then
  PANVK_DIR="$SCRIPT_DIR"
else
  echo "ERROR: build-mesa-panvk.sh not found in /usr/local/share/localdesktop-panvk or $SCRIPT_DIR" >&2
  exit 1
fi

if [ "$FORCE" -ne 1 ] && [ -r /opt/panvk-mesa/lib/libvulkan_panfrost.so ] && [ -r /opt/panvk-mesa/lib/libEGL_mesa.so.0 ]; then
  echo "/opt/panvk-mesa is already installed."
  if [ -t 0 ]; then
    read -rp "Rebuild and reinstall anyway? [y/N] " ans || ans=""
    case "$ans" in
      y|Y|yes|YES) ;;
      *) exit 0 ;;
    esac
  else
    exit 0
  fi
fi

echo "=== 1/3 Installing Mesa 27 build dependencies ==="
sudo pacman -Syu --needed --noconfirm \
  base-devel git curl clang llvm libclc spirv-llvm-translator spirv-tools glslang \
  rust rust-bindgen meson ninja cmake bison flex \
  python-packaging python-mako python-yaml \
  wayland-protocols xorgproto libx11 libxext libxfixes libxdamage \
  libxshmfence libxrandr libxxf86vm libxcb xcb-util-keysyms \
  libglvnd libdrm vulkan-icd-loader

echo
echo "=== 2/3 Preparing /opt/panvk-mesa ==="
sudo mkdir -p /opt/panvk-mesa
sudo chown -R "$USER:$USER" /opt/panvk-mesa

echo
echo "=== 3/3 Building & installing patched Mesa 27 (panvk-kbase + Zink) ==="
JOBS="${JOBS:-4}" LOCAL_PATCH_DIR="$PANVK_DIR/patches" bash "$PANVK_DIR/build-mesa-panvk.sh"
