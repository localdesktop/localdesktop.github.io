---
title: Testing and troubleshooting
---

## The development loop

Build with `scripts/build-flavor.sh`, then `adb install -r dist/AndroLomiri-<flavor>.apk`.

:::danger
Never uninstall to get around an install error without a backup. It deletes the guest rootfs.
:::

- Launching an already-running app (for example with `monkey`) re-creates the activity and panics in `webview.rs`, killing an install in progress. Check state with `ps`, logcat or a screenshot.
- Run one flavor at a time.
- Guest files are reachable with `adb shell run-as <package>`, under `files/rootfs/`.

## Experimenting with the session

Set `launch = "sleep 100000"` under `[command]` to park the session, then run things by hand through a PRoot shell. The path of `libproot.so` changes on every reinstall.

Mir drops clients that come from a different PRoot instance. To test an app, start it from a temporary hook in `/etc/androlomiri/session.d/` and remove the hook afterwards.

## Devices

| Device | GPU | Result |
|---|---|---|
| Moto G30 (Android 12) | Adreno 610 | Turnip and Zink work |
| Mali-based cloud phone | Mali (reports itself as Adreno) | No `/dev/kgsl-3d0`, so software rendering. Resolute apps crash with `SIGILL` in llvmpipe; `GALLIUM_DRIVER=softpipe` gets them to start. Trixie and Testing are fine |

Don't trust the GPU name Android reports; whether `/dev/kgsl-3d0` opens is what counts.

## Known issues

- No camera: the app requests no camera permission.
- No Battery page in System Settings.
- File Manager and Morph have crashed on first launch, then worked. Cause unknown.
- No AppArmor confinement, OpenStore, Libertine or Waydroid.
