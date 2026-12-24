---
title: Running Linux programs
description: How our PRoot starts the programs of Arch Linux on Android without root, what it pretends, what that costs, and how to watch it.
---

The programs of Arch Linux are ordinary processes of the app, on Android's kernel. [PRoot](https://github.com/localdesktop/proot-rs), in `proot/`, watches them and makes them see `files/arch` as `/`.

![How a program starts under PRoot](/img/inside/running-programs.svg)

Android doesn't start files from the app's data, but the app may map them into memory. So Android starts the loader, which came with the APK, and the loader maps the real program.

To run something in Linux from the app, use `arch(command, user)`. `None` is root:

```rust
run_logged(arch(SERVER, None), |line| log::info!("{line}"))
```

## Which calls stop

PRoot uses `ptrace`, like a debugger. On a phone, each stop takes hundreds of microseconds, and one thread serves them all. A seccomp filter picks the calls that stop:

| Call | Stops |
|---|---|
| About a hundred: those with a path, about users and permissions, `execve`, System V IPC | Always |
| `sendmsg`, `recvmsg` | Always: a filter can't see the address in them |
| `sendto`, `recvfrom` | With an address |
| `ioctl`, `mmap` | Some for terminals, the GPU, cameras and game controllers |
| `read`, `write`, `futex`, `poll` and all others | Never |

So computing and drawing cost next to nothing, and creating many small files costs the most.

The most frequent lookups, `NUMBERS` in `fast/shared.rs`, don't stop either: the program answers them itself in some microseconds. At their first stop, PRoot replaces the instruction with a jump into the loader. What is unusual still stops.

Before you add a call to a `TRAPPED` list, ask how often a browser makes it.

## Paths

`path/canon.rs` walks each path piece by piece, because links and `..` must stay inside of Linux. The new path goes into memory that PRoot reserves in every program, never onto the stack: Go's stacks are so small that it would destroy the next one. Use `Syscall::push` or `push_cstr`, which know the place.

Names of sockets can have 108 bytes. Longer ones go through a short link, `ldp-...`, in the app's files.

## Root without root

To Android, all files belong to the app. What the kernel refuses is written down next to the file: `.proot-meta-file.shadow.meta` has the mode, owner and group of `shadow`. `stat` and `sudo` go by that.

- **Rust code in the app sees these files**, and has to keep them in step: with `own` in `account.rs`, or `rename` in `apps/files/jobs.rs`. Linux programs don't see them.
- **It isn't a wall.** It keeps honest programs apart, not hostile ones.

### Hard links

Android refuses them. So `ln a b` moves the file to `/.proot.l2s/INODE`, and both names become links to it. The size of `INODE.links` is the number of names. Before you delete a name, see `release` in `apps/files/jobs.rs`. Count up before you make a name, and down after you delete one: then nothing is lost if the app ends in between.

The links contain `/data/data/<package>/files/arch`, so that folder can't move.

## What Android lacks

| Missing | Instead |
|---|---|
| System V IPC | `ext/sysvipc/` keeps the objects |
| Calls that Android answers with `SIGSYS` | `ext/android.rs` finds another way, or says "not implemented" |
| `/proc/stat`, `/proc/version` and others | `FAKE_FILES` in `process.rs` |
| Netlink sockets | One on which nothing arrives, for KWin |
| `/dev/udmabuf` | The shared memory itself, from `ext/ioctl.rs` |
| Cameras in `/dev` | [`ext/camera.rs`](/docs/developer/inside/bridging-sound-and-camera#camera) answers for them |
| Game controllers in `/dev/input` | [`ext/controller.rs`](/docs/developer/inside/handling-windows-and-input#game-controllers) answers for them |
| A name, given later, for a file made without one (`O_TMPFILE`) | The call fails, and programs take an ordinary file |

If the answer to a call is another call, the program makes the new one itself, right after. A signal can come in between, so test it with a program that has a fast timer.

### The GPU

Mesa's drivers for Adreno talk to Linux's `msm`, but Android has `kgsl`. The chip is the same, so `fast/msm.rs` translates between the two, inside the program. `gpu.rs` shows `/dev/kgsl-3d0` as a device in `/dev/dri`.

- All memory that could be a picture is a dmabuf from the start, because `kgsl` can't share it later.
- A program with a seccomp filter of its own, such as a sandbox, draws with the CPU.

## Options

There are no others. The app passes all but `-w`:

| Option | Why |
|---|---|
| `-r files/arch` | The `/` of Linux |
| `-w /root` | The folder to start in, `/` without it |
| `--bind=/dev`, `/proc`, `/sys` | The real ones |
| `--bind=/system/fonts` | Android's fonts |
| `--bind=.../tmp:/dev/shm` | Android has none |
| `--bind=/sdcard:/android` and `~/Android` | Android's files |
| `--bind=/storage`, `/mnt/media_rw` | SD cards and USB sticks |
| `--bind=.../camera/NAME:/dev/videoN` | The phone's cameras |
| `--bind=.../controllers:/dev/input` | Game controllers |
| `--bind=.../proc/.stat:/proc/stat` and others | `FAKE_FILES` |

## Several PRoots at once

The session, PulseAudio, `pacman` during setup and archives in Files each have their own, so one can fail alone. They share the files with their owners and links, but not users and System V IPC. To D-Bus and X11, a program of another PRoot is a stranger, and they refuse it.

When the first program of a PRoot ends, all others in it end too.

## Looking inside

`strace` and `gdb` can't work in there. PRoot prints instead, under the tag `RustStdoutStderr`. In the app, add `.env("PROOT_VERBOSE", "2")` in `proot()`. Level 1 has warnings, 2 also programs and children, 3 every call that stops.

For a single command, from a computer and with a debug build:

```sh
P=io.github.localdesktop
L=$(adb shell pm path $P | head -1 | sed 's/^package://; s|/base.apk.*||')/lib/arm64
R=/data/data/$P/files/arch
adb shell "run-as $P env PROOT_TMP_DIR=/data/data/$P/files \
  PROOT_LOADER=$L/libproot_rs_loader.so PROOT_VERBOSE=2 \
  $L/libproot_rs.so -r $R \
  --bind=/dev --bind=/proc --bind=/sys --bind=$R/tmp:/dev/shm \
  /usr/bin/env -i HOME=/root PATH=/usr/bin sh -c 'id; ls -l /etc/shadow'"
```

- **It works there and fails in the app:** look for `SIGSYS`. Android's filter isn't active under `adb`.
- **Is it the filter, or the lookups inside of the program?** `PROOT_NO_SECCOMP=1` turns both off.

## What doesn't work

- **Sandboxes, Flatpak, Snap:** Android blocks user namespaces.
- **Mounting, kernel modules, network settings:** root is only root towards files.
- **Programs for x86 or 32-bit ARM.**

## Where to look

| File in `proot/src/` | What |
|---|---|
| `supervisor.rs` | The loop that waits for stops |
| `seccomp.rs` | The filter |
| `syscall/`, `ext/` | What happens at a stop, and what we pretend |
| `execve/`, `bin/proot-rs-loader.rs` | Starting programs |
| `fast/` | What programs answer themselves |
| `path/` | Paths and sockets |

The app's side is `src/android/proot/process.rs`.
