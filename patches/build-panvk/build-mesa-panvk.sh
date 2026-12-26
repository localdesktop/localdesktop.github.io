#!/usr/bin/env bash
# Reproducible Mesa 27 PanVK-on-kbase + Zink/EGL-Kopper build for Local Desktop Mali (ARM64 glibc).
#
# Installs into /opt/panvk-mesa (untouched by pacman -Syu and Local Desktop's setup.rs cleanup).
#
# Usage (inside Arch ARM guest or an aarch64 glibc build environment):
#   bash build-mesa-panvk.sh --prepare-only   # fetch pinned Mesa + apply & verify all patches (no compile)
#   bash build-mesa-panvk.sh                  # prepare + meson + ninja + install into /opt/panvk-mesa
#
# Optional env vars:
#   WORK_DIR=/tmp/panvk-mesa-build   PREFIX=/opt/panvk-mesa   JOBS=4   CLEAN=1
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
LOCAL_PATCH_DIR="${LOCAL_PATCH_DIR:-$SCRIPT_DIR/patches}"

# Pinned immutable commits (never build from moving branches)
MESA_REPO="https://gitlab.freedesktop.org/mesa/mesa.git"
MESA_COMMIT="3d8cf514edb55209111fbda3dbc6d6cb48717af0"

PANVK_REPO_RAW="https://raw.githubusercontent.com/zenithblue-oss/panvk-kbase-android"
PANVK_COMMIT="df58ccc9ffddc78b953c963edec427a693579804"

UPSTREAM_PATCHES=(
  "patches/mesa-27/0001-mesa-27-port.patch"
  "patches/mesa-27/0007-panvk-kbase-do-not-lose-CSF-wakeups-between-threads.patch"
  "patches/mesa-27/0012-panvk-jm-cut-fragment-job-without-attachments.patch"
  "patches/mesa-27/0014-panvk-csf-cut-fragment-jobs-without-attachments.patch"
  "patches/mesa-27/0015-panvk-draw-nothing-with-an-empty-scissor.patch"
)

LOCAL_PATCHES=(
  "01-panvk-kbase-uio-shared-pages.patch"
  "02-egl-wayland-zink-kopper-without-render-node.patch"
  "03-wsi-kbase-dmabuf-present-sync.patch"
  "04-kraid-bindgen-fwrite-fix.patch"
)

WORK_DIR="${WORK_DIR:-/tmp/panvk-mesa-build}"
PREFIX="${PREFIX:-/opt/panvk-mesa}"
JOBS="${JOBS:-$(nproc 2>/dev/null || echo 4)}"
PREPARE_ONLY=0
CLEAN="${CLEAN:-0}"

for arg in "$@"; do
  case "$arg" in
    --prepare-only) PREPARE_ONLY=1 ;;
    --clean) CLEAN=1 ;;
    -h|--help)
      sed -n '2,12p' "$0"
      exit 0
      ;;
    *) echo "Unknown option: $arg" >&2; exit 2 ;;
  esac
done

SRC_DIR="$WORK_DIR/mesa"
BUILD_DIR="$WORK_DIR/build"
UP_CACHE="$WORK_DIR/upstream-patches"

mkdir -p "$WORK_DIR" "$UP_CACHE"

echo "=== 1. Fetching pinned upstream patches ($PANVK_COMMIT) ==="
for p in "${UPSTREAM_PATCHES[@]}"; do
  base="$(basename "$p")"
  dest="$UP_CACHE/$base"
  if [ ! -s "$dest" ]; then
    echo "  downloading $base..."
    curl -fsSL "$PANVK_REPO_RAW/$PANVK_COMMIT/$p" -o "$dest.tmp"
    mv "$dest.tmp" "$dest"
  else
    echo "  cached $base"
  fi
done

echo "=== 2. Fetching pinned Mesa ($MESA_COMMIT) ==="
if [ ! -d "$SRC_DIR/.git" ]; then
  git init "$SRC_DIR"
  git -C "$SRC_DIR" remote add origin "$MESA_REPO"
fi
if [ "$(git -C "$SRC_DIR" rev-parse HEAD 2>/dev/null || true)" != "$MESA_COMMIT" ]; then
  git -C "$SRC_DIR" fetch --depth 1 origin "$MESA_COMMIT"
  git -C "$SRC_DIR" checkout --force FETCH_HEAD
fi
git -C "$SRC_DIR" reset --hard "$MESA_COMMIT"
git -C "$SRC_DIR" clean -fdx

echo "=== 3. Applying upstream panvk-kbase Mesa 27 patches ==="
for p in "${UPSTREAM_PATCHES[@]}"; do
  base="$(basename "$p")"
  echo "  applying $base..."
  git -C "$SRC_DIR" apply "$UP_CACHE/$base"
done

echo "=== 4. Applying local Mali zero-copy + uAPI 1.38 + EGL Kopper patches ==="
for p in "${LOCAL_PATCHES[@]}"; do
  echo "  applying $p..."
  git -C "$SRC_DIR" apply "$LOCAL_PATCH_DIR/$p"
done

echo "All patches applied cleanly on Mesa $MESA_COMMIT."
if [ "$PREPARE_ONLY" = "1" ]; then
  echo "--prepare-only set; stopping before Meson/Ninja build."
  exit 0
fi

if [ "$(uname -m)" != "aarch64" ]; then
  echo "ERROR: Build step must run on aarch64 glibc (current host: $(uname -m))." >&2
  echo "Use --prepare-only on x86_64 to verify patches." >&2
  exit 1
fi

echo "=== 5. Checking Arch build dependencies ==="
NEEDED_CMDS=(clang clang++ rustc bindgen meson ninja pkg-config python3 glslangValidator wayland-scanner)
MISSING=()
for c in "${NEEDED_CMDS[@]}"; do
  command -v "$c" >/dev/null 2>&1 || MISSING+=("$c")
done
if [ "${#MISSING[@]}" -gt 0 ]; then
  echo "Missing build tools: ${MISSING[*]}" >&2
  echo "Install on Arch ARM with:" >&2
  echo "  pacman -S --needed base-devel clang llvm libclc spirv-llvm-translator spirv-tools glslang rust rust-bindgen meson ninja cmake bison flex python-packaging python-mako python-yaml wayland-protocols xorgproto libx11 libxext libxfixes libxdamage libxshmfence libxrandr libxxf86vm libxcb xcb-util-keysyms libglvnd libdrm vulkan-icd-loader" >&2
  exit 1
fi

echo "=== 6. Configuring Meson (prefix=$PREFIX) ==="
if [ "$CLEAN" = "1" ] || [ ! -f "$BUILD_DIR/build.ninja" ]; then
  rm -rf "$BUILD_DIR"
  CC=clang CXX=clang++ meson setup "$BUILD_DIR" "$SRC_DIR" \
    --prefix="$PREFIX" \
    --libdir=lib \
    -Dbuildtype=release \
    -Dplatforms=wayland,x11 \
    -Dgallium-drivers=zink,llvmpipe \
    -Dvulkan-drivers=panfrost \
    -Dpanfrost-kmds=kbase \
    -Degl=enabled \
    -Dgles1=disabled \
    -Dgles2=enabled \
    -Dopengl=true \
    -Dglx=dri \
    -Dglvnd=enabled \
    -Dgbm=disabled \
    -Dvalgrind=disabled \
    -Dlibunwind=disabled \
    -Dllvm=enabled \
    -Dshared-llvm=enabled
fi

echo "=== 7. Compiling & installing into $PREFIX (jobs=$JOBS) ==="
ninja -C "$BUILD_DIR" -j"$JOBS"
ninja -C "$BUILD_DIR" install

echo "=== 8. Writing self-contained Vulkan ICD and EGL glvnd manifests ==="
mkdir -p "$PREFIX/share/vulkan/icd.d" "$PREFIX/share/glvnd/egl_vendor.d"
cat > "$PREFIX/share/vulkan/icd.d/panfrost_icd.local.json" <<EOF
{
    "file_format_version": "1.0.0",
    "ICD": {
        "library_path": "$PREFIX/lib/libvulkan_panfrost.so",
        "api_version": "1.4.363"
    }
}
EOF

cat > "$PREFIX/share/glvnd/egl_vendor.d/50_panvk_mesa.json" <<EOF
{
    "file_format_version": "1.0.0",
    "ICD": {
        "library_path": "$PREFIX/lib/libEGL_mesa.so.0"
    }
}
EOF

echo "=== DONE: installed to $PREFIX ==="
ls -lh "$PREFIX/lib/libvulkan_panfrost.so" "$PREFIX/lib/libEGL_mesa.so.0"
