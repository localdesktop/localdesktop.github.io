# proot-rs

Another Rust implementation of [PRoot](https://proot-me.github.io), the ptrace-based tool that runs a Linux root filesystem without root. For arm64, on Android and on Linux.

It was originally written for [Local Desktop](https://github.com/localdesktop/localdesktop.github.io), an Android app written in Rust that runs desktop Linux on Android, where PRoot was the core component that made the app work. But PRoot is written in C, which was hard to maintain and to cross-compile together with the app's Rust code, so we wrote our own. Even though it was made for Local Desktop, any app that needs PRoot can use it.

![Arch Linux with its desktop, on an Android device without root](https://raw.githubusercontent.com/localdesktop/proot-rs/main/desktop.webp)

From Rust, it is one safe function to call, without C code or `unsafe`:

```rust
let args = ["-r", "./rootfs", "--bind=/dev", "--bind=/proc", "/bin/ls", "/"];
let config = proot_rs::Config::from_args(args.map(Into::into).to_vec())?;
let exit_code = proot_rs::run(config);
```

## Benchmark

| | proot-rs | [Termux's PRoot](https://github.com/termux/proot) | [PRoot](https://github.com/proot-me/proot) | [proot-me/proot-rs](https://github.com/proot-me/proot-rs) |
|---|---:|---:|---:|---:|
| Version | 0.2.0 | 5.1.107 | 5.5.0 | 0.1.0 |
| Written in | Rust | C | C | Rust |
| Look up a file | **20 µs** | 360 µs | 430 µs | crashes |
| Open and close a file | **15 µs** | 360 µs | 220 µs | crashes |
| `git status`, 2,000 files | **0.06 s** | 0.36 s | 0.34 s | crashes |
| `du -s /usr`, 260 MB | **0.11 s** | 1.5 s | 1.3 s | crashes |
| Start 100 programs | **0.45 s** | 0.59 s | 0.63 s | crashes |
| Compile 15 files with gcc | **1.1 s** | 2.0 s | no gcc | crashes |
| Install git and gcc with `apk` | 11.1 s | **9.0 s** | fails | crashes |

Medians in Alpine Linux on a OnePlus Open (Snapdragon 8 Gen 2, Android 16). Installing takes longer with proot-rs because it also remembers the owner of every file, so `chown` works. PRoot can't install gcc there, because Android refuses its hard links. The arm64 release of proot-me/proot-rs runs `cat` and `ls`, but every shell crashes with a bus error, and the tests start one.

## Install

```sh
cargo install proot-rs
```

This installs two programs, `proot-rs` and `proot-rs-loader`. Keep them in the same folder, or set `PROOT_LOADER` to the path of the second.

## Try it

On any arm64 Linux, as a normal user. This downloads Alpine Linux, installs git in it, and changes the owner of a file:

```sh
curl -sL https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/aarch64/alpine-minirootfs-3.25.1-aarch64.tar.gz |
    tar xz --one-top-level=alpine
proot-rs -r alpine --bind=/dev --bind=/proc --bind=/sys --bind=/etc/resolv.conf /bin/sh
```

```text
# id -un
root
# grep PRETTY /etc/os-release
PRETTY_NAME="Alpine Linux v3.25"
# apk add git
( 1/12) Installing brotli-libs (1.2.1-r0)
...
(12/12) Installing git-init-template (2.56.1-r0)
OK: 21.4 MiB in 28 packages
# git --version
git version 2.56.1
# echo hi > a; chown 5:6 a; ln a b; ls -ln
-rw-r--r--    2 5        6                3 Dec 24 07:42 a
-rw-r--r--    2 5        6                3 Dec 24 07:42 b
```

Outside, both files still belong to the user who started it. `apt` in Debian and `pacman` in Arch Linux work the same way.

## Use

```sh
proot-rs -r ./rootfs --bind=/dev --bind=/proc --bind=/sys /bin/sh
```

| Option | |
|---|---|
| `-r PATH` | The root filesystem |
| `--bind=HOST[:GUEST]` | Show a file or folder of the host in there, can be repeated |
| `-w PATH` | The folder to start in, `/` by default |

Always on: programs see themselves as root, with owners and modes that are remembered. Hard links work where Android refuses them, and System V IPC without the kernel's. Programs with a sandbox of their own, such as `bwrap`, Chromium and Firefox, work on kernels without namespaces: user, mount, process id and network namespaces are played. So are the lists of network interfaces that Android hides. When the first program ends, the others are ended too.

| Variable | |
|---|---|
| `PROOT_LOADER` | The path of `proot-rs-loader` |
| `PROOT_TMP_DIR` | A writable folder, `/tmp` by default |
| `PROOT_VERBOSE` | 1 for warnings, 2 for programs, 3 for system calls |
| `PROOT_NO_SECCOMP` | Stop at every system call, to find problems with the filter |

## Limits

- Only arm64, both the device and the programs in the root filesystem.
- `strace` and `gdb` don't work inside.
- Hard links are symlinks with absolute paths, so they break when the root filesystem is moved.
- It is not a sandbox, and neither are the namespaces it plays. Don't run programs with it that you don't trust.
- On Android, an app can only start programs that came with its APK. Package both as `lib*.so` and set `PROOT_LOADER`.

## License

GPL-3.0-or-later. Based on [PRoot](https://github.com/proot-me/proot), Copyright (C) 2015 STMicroelectronics, and [Termux's fork](https://github.com/termux/proot), both under GPL-2.0-or-later.
