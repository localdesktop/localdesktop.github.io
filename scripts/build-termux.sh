#!/data/data/com.termux/files/usr/bin/bash
# build-termux.sh: build the Local Desktop APK from Termux on Android
#
# Usage:
#   bash scripts/build-termux.sh
#
# On the phone itself `cargo apk` uses Termux's own toolchain, so no NDK, SDK or JDK is needed.

set -e

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"

echo "==> Local Desktop Termux build"
echo "    Repo: $REPO_ROOT"
echo ""

echo "[1/2] Installing Termux packages..."
pkg install -y rust 2>/dev/null | tail -3

echo "[2/2] Building APK..."
cd "$REPO_ROOT"
# MALLOC_TAG_LEVEL=0 avoids an LLVM/lld crash caused by Android pointer tagging
APK=$(MALLOC_TAG_LEVEL=0 cargo apk --release | tail -n 1)

if [ -f "$APK" ]; then
    echo ""
    echo "Build successful!"
    echo "   APK: $APK"
    echo "   Size: $(du -h "$APK" | cut -f1)"
else
    echo "Build failed: APK not found." >&2
    exit 1
fi
