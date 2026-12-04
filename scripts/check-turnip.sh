#!/bin/sh
# Is Turnip (GPU acceleration) working in AndroLomiri on this phone?
# Run it in AndroLomiri's Terminal app:   sh check-turnip.sh
# It changes nothing, and saves what it prints to ~/turnip-report.txt.

mesa=/opt/androlomiri-mesa
report="$HOME/turnip-report.txt"

check() {
    echo "== AndroLomiri Turnip check, $(date)"
    echo "phone: $(/system/bin/getprop ro.product.model 2>/dev/null) / $(/system/bin/getprop ro.soc.model 2>/dev/null)"
    echo "guest: $(. /etc/os-release && echo "$PRETTY_NAME")"

    echo
    echo "== 1. Qualcomm GPU device"
    if [ -r /dev/kgsl-3d0 ] && [ -w /dev/kgsl-3d0 ]; then
        echo "ok: /dev/kgsl-3d0"
    else
        echo "RESULT: NOT AVAILABLE - no usable /dev/kgsl-3d0"
        return
    fi

    echo
    echo "== 2. GPU drivers"
    if [ ! -x "$mesa/bin/vkprobe" ]; then
        echo "RESULT: NOT INSTALLED - $mesa is missing"
        return
    fi
    cat "$mesa/VERSION"

    echo
    echo "== 3. Turnip and Zink, with the same settings the desktop uses"
    # This terminal inherits the desktop's GPU settings; start clean so env.sh decides afresh.
    probe=$(
        unset VK_ADD_DRIVER_FILES VK_DRIVER_FILES MESA_VK_WSI_DEBUG MESA_LOADER_DRIVER_OVERRIDE \
            __EGL_VENDOR_LIBRARY_FILENAMES __GLX_VENDOR_LIBRARY_NAME LIBGL_KOPPER_DRI2 TU_DEBUG
        ANDROLOMIRI_GPU=1
        . "$mesa/env.sh" 2>&1
    )
    echo "$probe"

    echo
    echo "== 4. Is the running desktop using it?"
    desktop=no
    for dir in /proc/[0-9]*; do
        case "$(tr '\0' ' ' < "$dir/cmdline" 2>/dev/null)" in
            "lomiri --mode"*)
                grep -q libvulkan_freedreno "$dir/maps" 2>/dev/null && desktop=yes
                ;;
        esac
    done
    echo "Lomiri has Turnip loaded: $desktop"

    echo
    case "$probe" in
        *"GPU acceleration on"*)
            if [ "$desktop" = yes ]; then
                echo "RESULT: WORKING"
            else
                echo "RESULT: PARTLY - the test passes but the desktop is not using Turnip"
            fi
            ;;
        *"Zink cannot use it"*) echo "RESULT: NOT WORKING - Turnip sees the GPU, Zink cannot use it" ;;
        *) echo "RESULT: NOT WORKING - Turnip does not see the GPU" ;;
    esac
}

check 2>&1 | tee "$report"
echo
echo "Saved to $report - please send that file (or a screenshot of the end)."
