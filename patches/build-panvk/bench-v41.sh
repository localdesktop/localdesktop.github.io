#!/usr/bin/env bash
# Benchmark for Local Desktop v4.1.0: CPU (llvmpipe/lavapipe) vs Mali-G715 zero-copy (panvk-kbase + Zink).
# Keep the phone screen on and Local Desktop in the foreground while running!
#
# Usage (from [LAPTOP] or [PHONE SSH]):
#   MODE=cpu bash ~/panvk-build/bench-v41.sh 2>&1 | tee ~/bench-cpu.txt
#   MODE=gpu bash ~/panvk-build/bench-v41.sh 2>&1 | tee ~/bench-gpu.txt
set -euo pipefail

MODE="${MODE:-gpu}"
DUR="${DUR:-5}"
SIZE="${SIZE:-400x600}"
HEAVY_SIZE="${HEAVY_SIZE:-800x600}"
HIRES_SIZE="${HIRES_SIZE:-1920x1080}"

export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/1000}"
if [ -S "$XDG_RUNTIME_DIR/wayland-0" ]; then
  export WAYLAND_DISPLAY=wayland-0
elif [ -S "$XDG_RUNTIME_DIR/localdesktop" ]; then
  export WAYLAND_DISPLAY=localdesktop
fi
export DISPLAY="${DISPLAY:-:0}"
export vblank_mode=0

if [ "$MODE" = "gpu" ]; then
  unset LIBGL_ALWAYS_SOFTWARE MESA_VK_WSI_DEBUG PANVK_KBASE_TILER_IR
  source ~/panvk-build/panvk-zerocopy.env
else
  export LIBGL_ALWAYS_SOFTWARE=1
  unset MESA_LOADER_DRIVER_OVERRIDE LIBGL_KOPPER_DRI2 PANVK_KBASE_DRI3 LD_LIBRARY_PATH __EGL_VENDOR_LIBRARY_FILENAMES LIBGL_DRIVERS_PATH
  lvp=$(ls /usr/share/vulkan/icd.d/lvp_icd*.json 2>/dev/null | head -1 || true)
  [ -n "$lvp" ] && export VK_DRIVER_FILES="$lvp"
fi

T() {
  if [ -x /usr/bin/time ]; then
    /usr/bin/time -f "TIME wall=%es user=%Us sys=%Ss cpu=%P maxrss=%MKB" "$@" 2>&1
  else
    "$@" 2>&1
  fi
}
section() { echo; echo "=================== $* ==================="; }

section "run ($MODE)"
date
echo "WAYLAND_DISPLAY=$WAYLAND_DISPLAY  DUR=${DUR}s  SIZE=$SIZE"
eglinfo -B -p wayland 2>&1 | grep -iE 'vendor|renderer|version' | head -n 6
vulkaninfo --summary 2>&1 | grep -E 'deviceName|driverName|driverInfo|apiVersion' | head -n 6

section "1. OpenGL on-screen native Wayland (glmark2-wayland, $SIZE)"
T glmark2-wayland --size "$SIZE" \
    -b "build:use-vbo=true:duration=$DUR" \
    -b "texture:texture-filter=linear:duration=$DUR" \
    -b "shading:shading=phong:duration=$DUR" \
    -b "desktop:windows=4:effect=blur:blur-radius=5:separable=true:duration=$DUR" \
    -b "jellyfish:duration=$DUR" | tee /tmp/v41-gl-wl.txt | grep -E '^\[|Score|TIME|GL_RENDERER|error|Error' || true

section "2. OpenGL off-screen (glmark2 --off-screen, $SIZE)"
T glmark2 --off-screen --size "$SIZE" \
    -b "build:use-vbo=true:duration=$DUR" \
    -b "texture:texture-filter=linear:duration=$DUR" \
    -b "shading:shading=phong:duration=$DUR" \
    -b "desktop:windows=4:effect=blur:blur-radius=5:separable=true:duration=$DUR" \
    -b "jellyfish:duration=$DUR" | tee /tmp/v41-gl-off.txt | grep -E '^\[|Score|TIME|error|Error' || true

section "3. OpenGL heavy scenes off-screen (glmark2 --off-screen, $HEAVY_SIZE)"
T glmark2 --off-screen --size "$HEAVY_SIZE" \
    -b "terrain:duration=$DUR" \
    -b "refract:duration=$DUR" \
    -b "bump:bump-render=high-poly:duration=$DUR" \
    -b "shadow:duration=$DUR" \
    -b "ideas:speed=duration:duration=$DUR" \
    -b "buffer:update-method=subdata:duration=$DUR" | tee /tmp/v41-gl-heavy.txt | grep -E '^\[|Score|TIME|error|Error' || true

section "4. OpenGL 1080p light scenes off-screen (glmark2 --off-screen, $HIRES_SIZE)"
T glmark2 --off-screen --size "$HIRES_SIZE" \
    -b "build:use-vbo=true:duration=$DUR" \
    -b "texture:texture-filter=linear:duration=$DUR" \
    -b "shading:shading=phong:duration=$DUR" \
    -b "desktop:windows=4:effect=blur:blur-radius=5:separable=true:duration=$DUR" \
    -b "jellyfish:duration=$DUR" | tee /tmp/v41-gl-hires.txt | grep -E '^\[|Score|TIME|error|Error' || true

section "5. Vulkan headless (vkmark --winsys headless, $SIZE)"
T vkmark --winsys headless -s "$SIZE" \
    -b "vertex:duration=$DUR" -b "texture:duration=$DUR" -b "shading:duration=$DUR" -b "cube:duration=$DUR" \
    | tee /tmp/v41-vk-off.txt | grep -E '^\[|Score|TIME|FPS|rror' || true

section "SUMMARY ($MODE)"
for f in gl-wl:"GL Wayland on-screen  " gl-off:"GL off-screen $SIZE   " gl-heavy:"GL heavy $HEAVY_SIZE    " gl-hires:"GL 1080p $HIRES_SIZE    " vk-off:"Vulkan headless       "; do
  file="/tmp/v41-${f%%:*}.txt"; name="${f#*:}"
  score=$(grep -hE 'Score' "$file" 2>/dev/null | head -n1 || true)
  t=$(grep -hE '^TIME' "$file" 2>/dev/null | head -n1 || true)
  echo "$name: ${score:-N/A} | ${t:-N/A}"
done
rm -f /tmp/v41-*.txt
