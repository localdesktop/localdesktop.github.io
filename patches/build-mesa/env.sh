# Sourced by androlomiri-session. Routes Vulkan to Turnip on KGSL and OpenGL to Zink on top
# of it, but only when both really work; otherwise the distro's Mesa (llvmpipe) stays in charge.
# ANDROLOMIRI_GPU=0 opts out; ANDROLOMIRI_GPU=force skips the Zink check below.
mesa=/opt/androlomiri-mesa
icd=$mesa/share/vulkan/icd.d/freedreno_icd.aarch64.json

androlomiri_gpu_env() {
    export VK_ADD_DRIVER_FILES=$icd
    # The host compositor offers no dma-buf, so present through wl_shm/MIT-SHM.
    export MESA_VK_WSI_DEBUG=sw
    export __EGL_VENDOR_LIBRARY_FILENAMES=$mesa/share/glvnd/egl_vendor.d/50_androlomiri.json
    export __GLX_VENDOR_LIBRARY_NAME=androlomiri
    export MESA_LOADER_DRIVER_OVERRIDE=zink
    # Zink without a DRM render node: present through kopper (Vulkan WSI) on X11 and Wayland.
    export LIBGL_KOPPER_DRI2=1
    # Turnip holds GPUs it has not passed conformance on (the Adreno 610, say) at Vulkan 1.0,
    # which Zink cannot run on. noconform gives them their real feature set (1.3 on the A610).
    export TU_DEBUG="${TU_DEBUG:+$TU_DEBUG,}noconform"
}

# The probes say why they fail on stderr (the session traces this script into the app's log).
if [ "${ANDROLOMIRI_GPU:-1}" != 0 ] && VK_DRIVER_FILES=$icd "$mesa/bin/vkprobe" >&2; then
    # Turnip enumerates a GPU, but Zink can still refuse it (an Adreno 610 shows Vulkan 1.0, say),
    # and Mesa then falls back to softpipe without a word, which is slower than the distro's
    # llvmpipe. So try Zink first, in a subshell, and keep the settings only if it works.
    if [ "$ANDROLOMIRI_GPU" = force ] || (androlomiri_gpu_env; timeout 60 "$mesa/bin/vkprobe" --gl >&2); then
        androlomiri_gpu_env
        echo "androlomiri: GPU acceleration on (Turnip + Zink)" >&2
    else
        echo "androlomiri: Turnip found a GPU but Zink cannot use it, rendering in software" >&2
    fi
else
    echo "androlomiri: GPU acceleration off, rendering in software" >&2
fi
unset -f androlomiri_gpu_env 2>/dev/null
unset mesa icd
