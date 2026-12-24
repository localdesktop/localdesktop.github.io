---
title: "Device unsupported"
sidebar_label: Device unsupported
description: Why Local Desktop says "This device can't run Linux", how its PRoot support check works, and how a PRoot build flag caused it on phones that should work.
---

## Issue

Instead of the setup, Local Desktop shows a page that says **This device can't run Linux** on a phone that should work, often a recent one, while Termux with `proot-distro` works fine on the same phone.

## How the check works

As long as Arch Linux isn't installed, `setup()` in `src/android/proot/setup.rs` first calls `is_supported()` (`src/android/proot/process.rs`). It copies one Linux program out of the APK, `ld-linux-aarch64.so.1`, and runs it with `--help` through PRoot. If that fails, there's no point in downloading anything, so the app shows `assets/unsupported.html` instead, and logs:

```
Device Unsupported
```

The line before it starts with `PRoot support check`, and has the exit status and everything PRoot printed. That is where the real cause is.

## Known cause: PRoot built without `process_vm_readv`

PRoot used to be built with `API=21`. Bionic only declares `process_vm_readv()` from API 23, so PRoot's build-time feature check failed silently, and it was built without it (`libproot.so -V` printed `process_vm = no`).

Without `process_vm_readv`, PRoot reads the traced program's memory one word at a time with `ptrace(PTRACE_PEEKDATA)`. On recent Android kernels, that fails for the tagged heap pointers (`0xb4...`) that Bionic hands out. So the very first `execve()` couldn't read its own path, and the check failed with:

```
execve(...): Function not implemented
```

or `Bad address`.

## Solution

This was first fixed by building PRoot for API 23 ([#331](https://github.com/localdesktop/localdesktop.github.io/pull/331)). Our Rust PRoot (`proot/`) no longer depends on a build flag: it checks at startup whether `process_vm_readv` works, and otherwise reads the guest's memory through `/proc/<pid>/mem`.

If you still see the page with a current version, the other usual reasons are the app installed on an SD card (adoptable storage), or a rooted ROM or kernel that blocks `ptrace`. If neither applies, please [open an issue](https://github.com/localdesktop/localdesktop.github.io/issues) with the PRoot error from the logcat.
