#!/usr/bin/env bash
# M3.3 test: Launch Firefox natively on Wayland (zero-copy Zink on PanVK) in Local Desktop v4.1.0.
# Usage in [PHONE SSH]:
#   bash ~/panvk-build/m3-firefox-wayland.sh         # start GPU Firefox (about:support + WebGL Aquarium)
#   MODE=cpu bash ~/panvk-build/m3-firefox-wayland.sh # start CPU comparison
#   MODE=stop bash ~/panvk-build/m3-firefox-wayland.sh
set -euo pipefail

MODE="${MODE:-gpu}"
if [ "$MODE" = "stop" ]; then
  pkill -f -- '--profile /tmp/ff-wl-' && echo "Stopped test Firefox" || echo "No test Firefox running"
  exit 0
fi

command -v firefox >/dev/null 2>&1 || { echo "firefox missing (sudo pacman -S firefox)"; exit 1; }
pkill -f -- "--profile /tmp/ff-wl-$MODE" >/dev/null 2>&1 || true

export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/1000}"
if [ -S "$XDG_RUNTIME_DIR/wayland-0" ]; then
  export WAYLAND_DISPLAY=wayland-0
elif [ -S "$XDG_RUNTIME_DIR/localdesktop" ]; then
  export WAYLAND_DISPLAY=localdesktop
fi
export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"
export MOZ_ENABLE_WAYLAND=1
export XDG_SESSION_TYPE=wayland
export MOZ_SHM_NO_SEALS=1
unset DISPLAY

if [ "$MODE" = "gpu" ]; then
  source ~/panvk-build/panvk-zerocopy.env
else
  export LIBGL_ALWAYS_SOFTWARE=1
fi

PROFILE="/tmp/ff-wl-$MODE"
rm -rf "$PROFILE"
mkdir -p "$PROFILE"
cat > "$PROFILE/user.js" <<'JS'
user_pref("gfx.webrender.all", true);
user_pref("webgl.force-enabled", true);
user_pref("media.ffmpeg.vaapi.enabled", false);
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
JS

LOG="/tmp/firefox-wl-$MODE.log"
setsid nohup firefox --no-remote --profile "$PROFILE" "about:support" "https://webglsamples.org/aquarium/aquarium.html" </dev/null >"$LOG" 2>&1 &
PID=$!
echo "Started Firefox ($MODE, pid=$PID, WAYLAND_DISPLAY=$WAYLAND_DISPLAY), waiting 6s..."
sleep 6
echo "Running processes for profile: $(pgrep -fc -- "--profile $PROFILE" || true)"
tail -n 20 "$LOG" 2>&1 || true
