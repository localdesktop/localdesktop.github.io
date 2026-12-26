# Zero-Copy Mali-G715 GPU Acceleration (`mali_kbase` + PanVK + Zink)

Technical architecture and implementation reference for running Linux OpenGL, OpenGL ES, and Vulkan applications with zero-copy GPU presentation on Arm Mali (`mali_kbase`) devices in **Local Desktop** (validated on Pixel 9 Pro — Tensor G4, Mali-G715 MC7 / Valhall arch v11, `mali_kbase` DDK `K:r54p3` / uAPI `1.38`).

---

## 1. Architecture Overview

Local Desktop runs a single native Android NDK Wayland compositor + `egui` shell (`src/android/desktop/`) inside the app process, driving the device's Android Mali GLES3 driver via `SurfaceFlinger`. Linux guest processes run under `proot-rs` with the same Linux UID and kernel, so `/dev/mali0`, `/dev/dma_heap/system`, and Unix domain sockets (`$XDG_RUNTIME_DIR/wayland-0`) are shared directly across the host/guest boundary with no VM boundary.

```text
  Native Wayland GL/GLES apps                    Native Wayland Vulkan apps
  (Firefox WebRender + WebGL,                    (vkcube, Vulkan apps)
   Qt5/Qt6, GTK4, Electron)                               │
                 │                                        │
                 ▼                                        │
  Patched Mesa libEGL_mesa.so                             │
  (02-egl-wayland-zink-kopper-without-render-node)        │
  MESA_LOADER_DRIVER_OVERRIDE=zink                        │
  LIBGL_KOPPER_DRI2=1                                     │
                 │                                        │
                 ▼                                        ▼
          Zink (Kopper) ──────────► Patched Mesa 27 panvk-kbase (libvulkan_panfrost.so)
                                    • uAPI 1.38 shared USER_IO stride-16 fix (Patch 01)
                                    • Single queue group + tiler-OOM IR + CSG sync scope
                                    • PANVK_KBASE_DRI3=1 (sw_device=false, dmabuf WSI)
                                    • Allocates linear BOs from /dev/dma_heap/system
                                    • Renders directly on /dev/mali0 (Mali-G715 MC7)
                                    • Attaches kbase CQS64 hardware sync_file to dma-buf
                                                          │
                                      zwp_linux_dmabuf_v1 │ (SCM_RIGHTS dma-buf fd)
                                                          ▼
                                    Local Desktop Compositor (src/android/desktop/)
                                    • gpu.rs: detects /dev/mali0 (uAPI) + /dev/dma_heap/system
                                    • dmabuf.rs: advertises AR24/XR24 linear + rdev(/dev/mali0)
                                    • surface.rs: polls dma-buf fence asynchronously (ALooper)
                                    • gpu.rs::share_imported(): Gralloc5 AHB importBuffer
                                    • render.rs: binds AHB to EGLImageKHR / GL_TEXTURE_2D
                                    • give_back(): native fence waits for Android GPU read
                                                          │
                                                          ▼
                                    Android Mali GLES3 ──► SurfaceFlinger
```

---

## 2. Android Compositor & Zero-Copy `dma-buf` Import

### GPU Detection & Device Gating
- **`src/android/desktop/gpu.rs`:** Generalizes GPU detection via `GpuKind::{Adreno, Mali}` and `gpu_kind()`:
  - **Adreno:** opens `/dev/kgsl-3d0` + `GET_PROPERTY` (`chip >> 24 >= 6`) + `/dev/dma_heap/system` or `/dev/ion`.
  - **Mali:** opens `/dev/mali0` + `KBASE_VERSION_CHECK` ioctl (`0xc004_8034`, nr 52) + `/dev/dma_heap/system`.
  - `has_gpu()` returns `true` for both; `gpu_device()` returns `"/dev/kgsl-3d0"` or `"/dev/mali0"`.
- **Adreno-only paths gated on `is_adreno()`:**
  - `gpu::chip_for_mesa()` and `gpu::look_for_hint()` (KGSL register probe) are no-ops on Mali.
  - `src/android/proot/process.rs` binds `/dev/kgsl-3d0:/dev/dri/renderD128` and passes `PROOT_GPU_CHIP` only on Adreno (Mali accesses `/dev/mali0` directly via `--bind=/dev`).
  - `src/android/proot/setup.rs` installs `vulkan-freedreno` only on Adreno.

### Wayland `zwp_linux_dmabuf_v1` Advertisement
- **`src/android/desktop/server/mod.rs` & `dmabuf.rs`:**
  - `has_gpu()` enables the `ZwpLinuxDmabufV1` (v4) global on Mali.
  - `dmabuf::describe()` reports `std::fs::metadata(gpu_device()).rdev()` (`/dev/mali0`) as `main_device` and `tranche_target_device`, advertising `AR24`/`XR24` with linear modifier `0`.
  - `GlobalDispatch<ZwpLinuxDmabufV1, ()>` also emits v1–v3 `format`/`modifier` events for pre-v4 clients while preserving v4 feedback.
  - `CreateImmed` passes `is_drawn = has_gpu()` (`true` on Adreno & Mali) to `Buffer::map(...)` so `Buffer::memory()` exposes the `dma-buf` fd and `Buffer::is_whole()` validates size via `lseek(SEEK_END)`.

### Pixel Gralloc5 Zero-Copy `EGLImage` Import (`share_imported`)
- **Platform behavior on Pixel 9 Pro (`libGLES_mali.so` + `mapper.pixel.so`):**
  - `EGL_EXT_image_dma_buf_import` and `EGL_EXT_image_dma_buf_import_modifiers` are not exposed (`false`); only `EGL_ANDROID_image_native_buffer` (`true`) is supported.
  - Pixel Gralloc5 allocates `numFds = 2` (`fds[0]` = pixel `dma-buf`, `fds[1]` = shared metadata `dma-buf`), `numInts = 77`, and **16-pixel / 64-byte row stride alignment** (`400×600 → 400 px`, `1080×2400 → 1088 px`), matching PanVK's 64-byte linear row pitch.
  - Cloning `native_handle_t` in user memory (`gpu::share()` on Adreno) aborts in `mapper.pixel.so` (`get_crop_rect` → `mali_gralloc_reference_get_metadata_addr` `bad_optional_access`), because Gralloc5 tracks imported `native_handle_t*` pointers internally.
- **Solution (`share_imported()` in `src/android/desktop/gpu.rs`):**
  - Allocates/reuses a template `AHardwareBuffer` (`Model::of(size)`, `RGBA8888`, usage `0x133`) whose `stride` matches the client's `dma-buf` pixel stride.
  - Sends the template over a `SOCK_SEQPACKET` Unix `socketpair` via `AHardwareBuffer_sendHandleToUnixSocket`, reads the `SCM_RIGHTS` descriptor list via `recvmsg`, replaces `fds[0]` with the guest's `dma-buf` fd (preserving Gralloc5's metadata `fds[1]`), sends it back via `sendmsg`, and calls `AHardwareBuffer_recvHandleFromUnixSocket`.
  - Android's `libnativewindow` invokes Gralloc5's `importBuffer()`, returning a valid `AHardwareBuffer*` that binds cleanly to `eglCreateImageKHR(EGL_NATIVE_BUFFER_ANDROID)` and `glEGLImageTargetTexture2DOES`.
  - `render.rs` also retains an `EGL_LINUX_DMA_BUF_EXT` (`Image::from_dmabuf`) path for Mali devices whose EGL driver exposes it directly, plus automatic `glTexSubImage2D` fallback when Android's required stride differs from the client's stride.

## 3. Mesa 27 (`panvk-kbase` + Zink Kopper) Build & Patches

Built inside the ARM64 Arch guest using `patches/build-panvk/build-mesa-panvk.sh` and installed into `/opt/panvk-mesa` (isolated from `pacman -Syu` and `setup.rs`'s `/opt/localdesktop-mesa` cleanup).

### Pinned Base
- **Mesa:** `3d8cf514edb55209111fbda3dbc6d6cb48717af0` (Mesa `27.0.0-devel`)
- **`zenithblue-oss/panvk-kbase-android`:** `df58ccc9ffddc78b953c963edec427a693579804` (`patches/mesa-27/{0001,0007,0012,0014,0015}`, including `0007` which fixes 20 ms lost CSF wakeups across threads on Valhall v11)
- **Meson configuration:** `-Dplatforms=wayland,x11 -Dgallium-drivers=zink,llvmpipe -Dvulkan-drivers=panfrost -Dpanfrost-kmds=kbase -Degl=enabled -Dgles1=disabled -Dgles2=enabled -Dopengl=true -Dglx=dri -Dglvnd=enabled -Dgbm=disabled -Dbuildtype=release`

### Local Patch Queue (`patches/build-panvk/patches/`)
1. **`01-panvk-kbase-uio-shared-pages.patch`**
   - On `mali_kbase` uAPI 1.38 (Pixel 9 Pro), queues bound to one CSF group share their `USER_IO` input and output pages with CS index `n` fields at byte offset `16 * n`.
   - Probes page aliasing at group creation (`kbase_uio_detect_shared()`, overridable via `PANVK_KBASE_UIO_STRIDE`), routes all 8 `user_io` accesses (including Mesa 27's `kbase_subqueue_publish_batch()`) through `kbase_uio_page()`, and switches `panvk_cs_signal_scope()` to `MALI_CS_SYNC_SCOPE_CSG` when one-group tiler-OOM incremental rendering (`PANVK_KBASE_TILER_IR`) is active.
2. **`02-egl-wayland-zink-kopper-without-render-node.patch`**
   - Enables `MESA_LOADER_DRIVER_OVERRIDE=zink` + `LIBGL_KOPPER_DRI2=1` on Wayland and Surfaceless without `/dev/dri/renderD*`, avoids advertising a software `EGLDevice` (enabling Firefox Hardware WebRender), and ensures `ForceSoftware` (`LIBGL_ALWAYS_SOFTWARE=1`) still selects `swrast`.
3. **`03-wsi-kbase-dmabuf-present-sync.patch`**
   - Mesa 27's `panvk-kbase` exports real hardware kernel `sync_file` fences via `kbase_kmod_csf_export_cqs64_fence()`, which WSI attaches to the `dma-buf` (`DMA_BUF_IOCTL_IMPORT_SYNC_FILE`) so Local Desktop's `Buffer::unfinished()` polls completion asynchronously in `ALooper`.
   - This patch adds a `WaitForFences` fallback in `wsi_common_queue_present()` only when `wsi->disable_unordered_submits && !swapchain->image_info.explicit_sync && swapchain->dma_buf_semaphore == VK_NULL_HANDLE`.
4. **`04-kraid-bindgen-fwrite-fix.patch`**
   - Works around Clang 23 + `rust-bindgen` 0.73.2 emitting `size_t` as `__BindgenOpaqueArray8<[u8; 8]>` on `fwrite` in `src/panfrost/compiler/kraid/decode.rs`.

### Building `/opt/panvk-mesa` on Device
On Mali devices, Local Desktop embeds `build-mesa-panvk.sh` and patches `01`–`04` into `/usr/local/share/localdesktop-panvk/` and installs a launcher entry (**Install Mali GPU**) plus `~/Desktop/install-mali-gpu.sh` (which calls `/usr/local/bin/install-mali-gpu`).

To run manually from a terminal:
```bash
# One-step dependency + /opt/panvk-mesa install (no benchmarks, no git clone of this repo):
install-mali-gpu

# Or run the underlying Mesa build script directly:
bash patches/build-panvk/build-mesa-panvk.sh --prepare-only
sudo mkdir -p /opt/panvk-mesa && sudo chown -R "$USER:$USER" /opt/panvk-mesa
JOBS=4 bash patches/build-panvk/build-mesa-panvk.sh
```
*(Requires `base-devel git curl clang llvm libclc spirv-llvm-translator spirv-tools glslang rust rust-bindgen meson ninja cmake bison flex python-packaging python-mako python-yaml wayland-protocols xorgproto libx11 libxext libxfixes libxdamage libxshmfence libxrandr libxxf86vm libxcb xcb-util-keysyms libglvnd libdrm vulkan-icd-loader`.)*

## 4. Guest Session & App Integration

- **Session environment (`patches/build-panvk/panvk-zerocopy.env` → `/etc/profile.d/zz-localdesktop-mali.sh`):**
  - `setup_session()` in `src/android/proot/setup.rs` embeds and writes `/etc/profile.d/zz-localdesktop-mali.sh` on Mali (prefixed `zz-` so it runs after `localdesktop.sh`, when `WAYLAND_DISPLAY` is already set).
  - Sets `VK_DRIVER_FILES`, `__EGL_VENDOR_LIBRARY_FILENAMES`, `LD_LIBRARY_PATH=/opt/panvk-mesa/lib`, `LIBGL_DRIVERS_PATH`, `MESA_LOADER_DRIVER_OVERRIDE=zink`, `LIBGL_KOPPER_DRI2=1`, `PANVK_KBASE_DRI3=1`, plus `MOZ_ENABLE_WAYLAND=1`, `QT_QPA_PLATFORM="wayland;xcb"`, and `ELECTRON_OZONE_PLATFORM_HINT=auto`.
  - Respects `LIBGL_ALWAYS_SOFTWARE=1` (via `/etc/profile.d/gpu.sh`; for per-app fallback in an active shell on builds prior to updated Patch 02, pass `LIBGL_ALWAYS_SOFTWARE=1 MESA_LOADER_DRIVER_OVERRIDE=llvmpipe <app>`).
- **X11 / `xwayland-satellite` apps:**
  - `xwayland-satellite` on `:0` does not expose X11 DRI3 without `/dev/dri/renderD*`, so X11 OpenGL/Vulkan apps fail swapchain creation (`No DRI3 support detected`) unless `MESA_VK_WSI_DEBUG=sw` is set for that app.
  - `MESA_VK_WSI_DEBUG` is intentionally left unset globally so all native Wayland clients keep zero-copy `dma-buf` presentation.
- **VLC 3.x (`setup_mali_vlc()` in `src/android/proot/setup.rs`):**
  - VLC 3.x's embedded Qt video widget hands out an X11 window ID when `DISPLAY` is set, forcing `egl_x11` onto `xwayland-satellite` (`zink: could not create swapchain` → black screen; `--no-embedded-video` / `egl_wl` stalls on Wayland).
  - On Mali, `setup_mali_vlc()` writes `/usr/local/bin/vlc` (`MESA_VK_WSI_DEBUG=sw` + `--vout=gles2 --avcodec-hw=none`) and patches `~/.local/share/applications/vlc.desktop` (when `/usr/share/applications/vlc.desktop` is present) so dock and file-manager launches use Mali GLES2 for YUV→RGB conversion and scaling inside VLC's normal window.

## 5. Verification & Measured Benchmarks (Pixel 9 Pro)

Head-to-head comparison measured on Pixel 9 Pro (`Mali-G715 MC7`, `mali_kbase` uAPI `1.38`) running release **Local Desktop v4.1.1** (`DUR=5s` per scene, identical guest Arch packages):

| Benchmark | Original v4.1.1 (`llvmpipe`/`lavapipe`) | Fork v4.1.1 (`Mali-G715` Zero-Copy) | Speedup / CPU |
|---|---|---|---|
| **GL On-Screen Wayland (`glmark2-wayland`)** | **84** (`desktop blur` 21, `jellyfish` 80, `shading` 86; `261%` CPU) | **686** *(709 on 4 scenes: `texture` 756, `shading` 742, `desktop blur` 555, `jellyfish` 784; `960×1938`)* | **8.2×** (**3.4×** less CPU, `76%`) |
| **GL Off-Screen `400×600`** | **216** (`381%` CPU) | **783** (`build` 1012, `texture` 1012, `shading` 969, `desktop blur` 306, `jellyfish` 625) | **3.6×** (**5.4×** less CPU, `71%`) |
| **GL Heavy `800×600`** (`terrain` / `refract`) | **88** (`terrain` **6**, `refract` **13**, `bump` 76, `shadow` 142; `343%` CPU) | **345** (`terrain` **79**, `refract` **211**, `bump` 730, `shadow` 492) | **3.9×** (**13.2× / 16.2×** on `terrain`/`refract`; `61%` CPU) |
| **GL 1080p Off-Screen `1920×1080`** | **131** (`desktop blur` 18, `jellyfish` 50; `508%` CPU) | **675** (`build` 985, `texture` 898, `shading` 858, `desktop blur` 166, `jellyfish` 476) | **5.2×** (**8.2×** less CPU, `62%`) |
| **Vulkan Headless `400×600` (`vkmark`)** | **223** (`vertex` 124, `texture` 299, `shading` 116, `cube` 356; `335%` CPU) | **2738** (`vertex` 2776, `texture` 2806, `shading` **2596**, `cube` **2777**; `PANVK_KBASE_DRI3=0`) | **12.3×** (**8.8×** less CPU, `38%`) |
| **GL On-Screen X11 `build` (`DISPLAY=:0`)** | 126 FPS *(v4.0.0 CPU baseline)* | **855 FPS** (`400×600`, `xwayland-satellite` + `MESA_VK_WSI_DEBUG=sw`) | — |
| **Firefox `about:support` (`wayland-0`)** | `WebRender (Software)` | **`WebRender` (Hardware)** + `zink Vulkan 1.4 (Mali-G715)` | Hardware WebRender |
| **Firefox WebGL Aquarium (`500` / `5000` fish)** | 15–18 / 8–9 FPS *(v4.0.0 CPU baseline)* | **40–60** *(60 Hz cap)* / **16–17 FPS** *(external monitor)* | ~3× / ~2× |

*(Live `logcat` confirmation on the release build: `Mali probe: AHB gpu::share (64x64) -> ok=true err=0x0` and `dmabuf zero-copy: AHardwareBuffer share ok ((960, 1938), stride=960 px)`.)*

Verification scripts in `patches/build-panvk/`: `m3-verify.sh`, `m3-firefox-wayland.sh`, and `bench-v41.sh`.

## 6. Known Limitations & Future Work

- **`vkmark` with `PANVK_KBASE_DRI3=1`:** `vkmark` specifically fails on `vkAcquireNextImageKHR` with `VK_ERROR_OUT_OF_HOST_MEMORY` when `PANVK_KBASE_DRI3=1` is set (even in headless mode; `PANVK_KBASE_DRI3=0` runs `vkmark --winsys headless` normally). Real Vulkan/Zink clients (`vkcube --wsi wayland`, `glmark2-wayland`, Firefox) work cleanly with `PANVK_KBASE_DRI3=1`.
- **60 Hz `wp_presentation` refresh constant:** `src/android/desktop/server/surface.rs` hardcodes `REFRESH = 1_000_000_000 / 60`; reporting the panel's actual 120 Hz period when `AChoreographer` runs at 120 Hz has not been wired yet.
- **LLVM ABI coupling on `pacman -Syu`:** `/opt/panvk-mesa` links against Arch's shared `libLLVM.so`. After a future major LLVM upgrade in Arch, re-run `build-mesa-panvk.sh` (or switch to `-Dshared-llvm=disabled`).
- **AFBC modifiers:** Only linear (`modifier = 0`) `dma-buf` sharing is currently used; `EGL_ANDROID_image_native_buffer` on Pixel 9 Pro does not expose AFBC modifier negotiation directly.

## 7. Files Added & Modified

### Modified in `src/android/`
- `src/android/desktop/gpu.rs` — `GpuKind::{Adreno, Mali}`, `/dev/mali0` probe, `gpu_device()`, Gralloc5 `share_imported()`, startup probe helpers
- `src/android/desktop/render.rs` — `EGL_LINUX_DMA_BUF_EXT` support, `share_imported()` integration, diagnostic logging, `probe_mali_early()`
- `src/android/desktop/server/dmabuf.rs` — `gpu_device()` `rdev` reporting and v1–v3 `GlobalDispatch<ZwpLinuxDmabufV1, ()>`
- `src/android/desktop/server/mod.rs` — `ZwpLinuxDmabufV1` global registration update
- `src/android/desktop/mod.rs` — re-exports `probe_mali_early`
- `src/android/app/build.rs` — calls `probe_mali_early()` at startup
- `src/android/proot/process.rs` — gates KGSL `renderD128` bind on `is_adreno()` and `/dev/udmabuf` on `!has_gpu()`
- `src/android/proot/setup.rs` — gates `vulkan-freedreno` on `is_adreno()`, manages `/etc/profile.d/zz-localdesktop-mali.sh` and `setup_mali_vlc()`
- `src/android/AndroidManifest.xml` — fork package ID (`io.github.localdesktop.riag`) for side-by-side installation

### Added in `patches/build-panvk/` & `docs/`
- `patches/build-panvk/build-mesa-panvk.sh` — reproducible Mesa 27 build script targeting `/opt/panvk-mesa`
- `patches/build-panvk/install-mali-gpu.sh` — one-step guest installer (embedded by `setup.rs` into `/usr/local/bin/install-mali-gpu`, **Install Mali GPU** launcher entry, and `~/Desktop/install-mali-gpu.sh`)
- `patches/build-panvk/panvk-zerocopy.env` — Mali zero-copy session environment (embedded by `setup.rs`)
- `patches/build-panvk/patches/01-panvk-kbase-uio-shared-pages.patch`
- `patches/build-panvk/patches/02-egl-wayland-zink-kopper-without-render-node.patch`
- `patches/build-panvk/patches/03-wsi-kbase-dmabuf-present-sync.patch`
- `patches/build-panvk/patches/04-kraid-bindgen-fwrite-fix.patch`
- `patches/build-panvk/bench-v41.sh`, `m3-verify.sh`, `m3-firefox-wayland.sh`
- `docs/mali-zero-copy.md` — this document

