---
title: Running Linux programs
description: How our PRoot starts Arch Linux programs on Android without root, what it pretends, what it costs, and how to debug a program that behaves oddly.
---

Arch Linux in Local Desktop has no virtual machine and no root. Its programs run directly on Android's kernel, as ordinary processes of the app. **PRoot** sits next to them and makes them believe that `files/arch` is `/`, that they may be root, and that the kernel offers everything a Linux distribution expects.

Our PRoot is a Rust workspace of its own in `proot/`, with two programs: the **tracer**, which watches the Linux programs, and the **loader**, which starts them. It replaced the C program of the same name, which explains some of its file names. In this page, *guest* means a Linux program and *host* means Android's view of things.

From the rest of the app you only need one function. `arch(command, user)` in `src/android/proot/process.rs` returns a `Command` that runs a shell command in Arch, as root or as the desktop's user:

```rust
run_logged(arch(SERVER, None), |line| log::info!("{line}"))
```

## Starting a program

Android doesn't let an app execute files from its own data folder, and that's where all of Arch Linux is. Only what came with the APK can be executed. But an app may still *map* a file of its own into memory and run the code in there, the way libraries are loaded. So we ship the loader in the APK, [disguised as a library](/docs/developer/inside/packaging-the-app). Android executes that every time, and it maps the real program:

![One process goes from the shell's execve through the tracer, which swaps in the loader, to the kernel, then the tracer writes what to map, the loader maps ls, and ls runs.](/img/inside/running-programs.svg)

1. A guest calls `execve`. The tracer stops it, finds the file, follows `#!` lines (up to five, like Linux) and reads the ELF headers, the table at the start of a program that says what goes where in memory.
2. It replaces the path with the loader's, and lets the kernel go on. The arguments and the environment are still those of the real program.
3. Before the loader's first instruction, the tracer writes a small script onto its stack: reserve a piece of memory for the tracer, open this file, map these parts of it here, jump there.
4. The loader does that for the program and for `ld-linux`, which loads the program's libraries. It corrects what the kernel told the process about itself (the *auxiliary vector*), and jumps.

The loader has no libc and allocates nothing, because it lives in a process that belongs to someone else. It's about 2.5 KB. Both sides share the format of the script in `loadscript.rs`, so change it once and both follow.

## Which system calls stop

The tracer uses `ptrace`, the interface that debuggers use. A traced process stops, the tracer reads and changes its registers, and the process continues. Most of these calls stop twice: on the way in, where we change the path, and on the way out, where we repair the registers and the answer. Each stop switches between processes, so the most important thing about PRoot's speed is what *doesn't* stop.

A **seccomp filter**, a tiny program that the kernel runs on every system call, decides that. About a hundred calls always stop: those with a path in them, those about users and permissions, some about sockets, `execve`, and System V IPC. All others (`read`, `write`, `mmap`, `futex`, `poll`) never reach us. A few are sorted by their arguments:

- `ioctl` stops only for eight requests, five of them about terminals, so the graphics driver never waits for us.
- `sendto` and `recvfrom` stop only with an address, so a connected stream doesn't.
- `sendmsg` and `recvmsg` always stop. A filter can't look behind a pointer, and the address is behind one.

So computing, drawing and moving data cost next to nothing extra, while opening, listing and checking files does. Expect `git status`, `ls -l` and the start of a big program to be the slow cases. One tracer is also a single thread: ten busy processes queue in front of it.

Before you add a call to a `TRAPPED` list, ask how often a browser makes it. To see what the filter saves, time a command with the recipe [below](#looking-inside), without `LDPROOT_VERBOSE=2`, then again with `LDPROOT_NO_SECCOMP=1` next to `PROOT_LOADER`. That turns the filter off, and every call stops.

## Translating paths

A guest that opens `/etc/passwd` must get `/data/data/io.github.localdesktop/files/arch/etc/passwd`. Putting a prefix in front isn't enough: a symlink in Arch points to a path in Arch, `..` must stop at the guest's `/`, and some folders come from elsewhere. So `path/canon.rs` walks the path piece by piece, as the kernel would.

The kernel reads the new path from the guest's own memory, so we need a place there that nobody else uses. The first line of the loader's script maps one, before the loader opens anything, because its own `openat` needs it already. Each thread gets a slot in it (`Slot` in `tracee.rs`), large enough for the two longest paths, because a call like `rename` has two:

```rust
pub const SCRATCH_ADDRESS: u64 = 0x2f_0000_0000;
/// Enough for the two longest paths.
pub const SCRATCH_SLOT: u64 = 2 * 4096;
pub const SCRATCH_SLOTS: u64 = 2048;
```

These two choices in `arch.rs` have a reason:

- **Not the stack.** Free space below a program's stack looks like the obvious place. But Go gives its small threads stacks of 2 KB, right next to each other, so a path written there destroys a neighbour's stack, and the program crashes at random. It's only the fallback now, for example for a thread beyond the last slot.
- **Not just any address.** The memory lies above the loader, and outside of `0x10_0000_0000` to `0x20_0000_0000`, where programs built with AddressSanitizer (a tool that finds memory bugs) keep their notes.

To hand something to the kernel, always use `Syscall::push` or `push_cstr`. They pick the slot, and the registers are put back when the call returns.

Answers go the other way: `readlink`, `getcwd` and the names of sockets are translated back. `/proc/self/exe` names the program instead of the loader, because many programs look for their files next to it.

Socket names have a trap of their own. The kernel allows 108 bytes, and our prefix eats many of them. Longer ones go through a short symlink called `ldp-…` in the app's files folder (`path/socket.rs`). Its name depends only on the path, so every PRoot finds the same one.

## Root without root

In Android's eyes all of this is one user, the app's. `pacman` still wants to give files to root. So `ext/fake_id0` writes down what the kernel refuses: next to `shadow` lies `.proot-meta-file.shadow.meta`, with three lines for mode, owner and group. `stat` shows what is in there, and a file without one belongs to whoever asks. `sudo` works because of it too: its record says "owned by root, set-user-ID", so the tracer treats the process as root.

- **From the app's side you see these files.** Rust code that creates, moves or deletes something in `files/arch` has to keep the record in step. `own` and `owner_record` in `account.rs` and `rename` in the file manager's `jobs.rs` do that.
- **Access lists are refused.** Besides the mode, Linux knows ACLs (rules for single users). Setting one works on Android, but it also changes the real mode of the file, and our record doesn't notice. So `setxattr` answers "not supported" for them, and programs fall back to `chmod`, which we write down.
- **Guests don't see the records.** `ext/hidden_files.rs` takes every name that starts with `.proot` out of folder listings. Otherwise `makepkg` would pack them.
- **It isn't a wall.** Permissions between Linux users are checked by us, from these files. They keep honest programs apart, not hostile ones.

## Hard links

Android refuses hard links (two names for one file) in the app's data. Packages contain them and `git` makes them, so `ext/link2symlink.rs` builds them out of symlinks. The first `ln a b` moves the file to `/.proot.l2s/INODE`, and both names become symlinks to it. The *size* of `INODE.links` is the number of names, so changing the count is a single call. All PRoots take turns with a lock on that folder.

If the app is killed in the middle, at worst a file is left that nobody needs. That depends on the order, so keep it: count up before you make a name, count down after you deleted one. Rust code that deletes files has to do the same, see `release` in `jobs.rs`.

Older versions kept the file next to its first name, and lost it when the folder was moved. The first start with a newer version converts those, and continues later if it's interrupted.

The symlinks hold absolute paths on Android. That's why `src/core/config.rs` insists on `/data/data/<package>/files/arch` where it can, and why you should use exactly that path by hand.

## Things Android's kernel lacks

- **System V IPC** (shared memory, semaphores and message queues from the 1980s, which databases and some X11 programs still use) isn't in Android's kernels. The tracer keeps the objects itself, in `ext/sysvipc/`.
- **Android has a filter too.** It answers calls that apps shouldn't make with the signal `SIGSYS`, which ends most programs. `ext/android.rs` catches it, and either does the call another way or answers "not implemented", after which libc tries an older one.
- **Files that Android hides.** `/proc/stat`, `/proc/version` and a few others are covered by files that setup writes. Without `/proc/bus/pci/devices`, for example, Firefox loses the GPU.
- **Devices that Android keeps for itself.** Programs that look for hardware listen on a netlink socket, which apps may not open. KWin doesn't start without it, so it gets a normal socket on which nothing ever arrives. It also wants `/dev/udmabuf`, which turns shared memory into a buffer for graphics chips. Since no chip will ever see it, `ext/ioctl.rs` hands out the shared memory itself.

### One call in place of another

Sometimes the answer to a call is another call: `accept` becomes `accept4`, and waiting for a semaphore becomes `ppoll`. When we see such a call, Android's filter has already refused it, and only the program itself can make a new one. So the tracer changes the number and the arguments, and sets the program back by one instruction. It then makes the new call as if that had been its own idea.

The trap is a signal that arrives in between. The program first runs its handler for the signal, and the first call of that handler would be taken for the new one. So `on_stop` in `supervisor.rs` calls `sysvipc::interrupted`, which puts the program's own call back, to be made again after the handler. **If you add such a call, test it with a program that gets signals all the time**, like one with a fast timer.

## The options we pass

Our PRoot knows four options, and stops with `unknown option` at any other. Pretending to be root, System V IPC, hiding our own files and ending everything with the first program are always on. `arch()` passes these:

| Option | Why |
|---|---|
| `-r files/arch` | The guest's `/` |
| `--link2symlink` | Makes the folder for hard links, and converts old ones |
| `--bind=/dev`, `/proc`, `/sys` | The real ones. More binds cover single files, with a stand-in from `FAKE_FILES` |
| `--bind=/system/fonts` | Linux apps use Android's fonts too |
| `--bind=…/tmp:/dev/shm` | Android has no `/dev/shm` |
| `--bind=/sdcard:/android` and `~/Android` | Shared storage, if the user allowed it |

The fourth, `-w`, sets the folder to start in. A bind whose source doesn't exist on this phone is skipped, with a warning at level 1 (see [below](#looking-inside)).

After the options comes `env -i`, so nothing of the app's environment leaks into Linux.

## Several PRoots at once

The session has one PRoot, and everything the user starts is a child of its login shell. PulseAudio, `pacman` during setup, and packing or unpacking an archive in the file manager have their own. If one fails, the others go on, and apps don't queue behind a big `tar`.

They share the files, with the records of owners, hard links and sockets. They don't share what a tracer keeps in its memory: who is which user, and System V IPC. So a program in one PRoot looks like a stranger to a server in another. D-Bus and X11 refuse it, which is why our terminal starts its shell from the session and not with `arch()`, and why PulseAudio is told to accept anyone.

When the first program of a PRoot ends, the rest are killed, and its exit code is PRoot's (128 plus the number for a signal). The kernel also ends all guests if the tracer dies.

## Looking inside

`strace` and `gdb` can't work in the guest: a process has one tracer at most, and it's ours. But that tracer can talk. `LDPROOT_VERBOSE=2` in its environment logs every program, child, exit code and `SIGSYS`. Level 1 has only warnings, and level 3 also every call that stops, with its arguments and result:

```text
proot: [10702] execve /usr/bin/runuser
proot: [10702] new child 10703 (flags 0x1200011)
proot: [10703] execve /usr/bin/bash
```

In the app, add `.env("LDPROOT_VERBOSE", "2")` in `proot()`, and read it in the [logs](/docs/developer/reading-the-logs) under the tag `RustStdoutStderr`. For a single command, start your own PRoot from the computer (with a debug build):

```sh
P=io.github.localdesktop
L=$(adb shell pm path $P | head -1 | sed 's/^package://; s|/base.apk.*||')/lib/arm64
R=/data/data/$P/files/arch
adb shell "run-as $P env PROOT_TMP_DIR=/data/data/$P/files \
  PROOT_LOADER=$L/liblocaldesktop_proot_loader.so LDPROOT_VERBOSE=2 \
  $L/liblocaldesktop_proot.so -r $R --link2symlink \
  --bind=/dev --bind=/proc --bind=/sys --bind=$R/tmp:/dev/shm \
  /usr/bin/env -i HOME=/root PATH=/usr/bin sh -c 'id; ls -l /etc/shadow'"
```

One trap: Android's filter doesn't apply to what you start with `adb`. The line `proot: kernel:` in the log says `host_seccomp: false` there and `true` in the app. If something works from `adb` and fails in the app's terminal, look for `SIGSYS`.

## What doesn't work

- **User namespaces**, the kernel feature behind most sandboxes, are blocked by Android. Flatpak and Snap are built on them and don't work. For other programs, [setup](/docs/developer/inside/setting-up-linux#what-is-written-at-every-start) installs a stand-in for the sandbox tool `bwrap` and turns off the sandboxes of Electron and WebKit, and `entries.rs` adds `--no-sandbox` for apps built on Chromium.
- **Real privileges**: mounting, loading modules, changing the network. Root is only root towards files.
- **Programs for other processors**, 32-bit ARM included. The tracer only knows arm64.

## Where to look

| File | What |
|---|---|
| `src/android/proot/process.rs` | The command line, `arch()`, and the test if a phone can run PRoot |
| `proot/tracer/src/supervisor.rs` | The loop that waits for stops, signals and exits |
| `proot/tracer/src/seccomp.rs` | The filter |
| `proot/tracer/src/syscall/` | What happens at every stop, in which order |
| `proot/tracer/src/tracee.rs`, `arch.rs` | What we know about each thread, its slot, and the fixed addresses |
| `proot/tracer/src/execve/`, `proot/loader/` | Starting programs |
| `proot/tracer/src/path/` | Translating paths and socket names |
| `proot/tracer/src/ext/` | Everything we pretend |
