---
title: Running and debugging
description: Run Local Desktop on a phone from VS Code or a shell, stop at breakpoints, and control the device with tools that coding agents can use too.
---

The **Local Desktop Dev** extension for VS Code, Cursor and VSCodium builds, installs and debugs with one key.

![A breakpoint in Rust code on a phone](/img/debugging-capability.webp)

## Debug with F5

1. On the phone, tap **Settings > About phone > Build number** seven times. Then turn on **Developer options > USB debugging**, and connect the phone.
2. Install the extension from [Open VSX](https://open-vsx.org/extension/mister-teddy/localdesktop-dev). VS Code takes the `.vsix` file from that page, with **Install from VSIX**. Also install [CodeLLDB](https://marketplace.visualstudio.com/items?itemName=vadimcn.vscode-lldb), for the breakpoints.
3. Run **Local Desktop: Check Environment**. It names what is missing, and how to get it.
4. Press F5.

Breakpoints work everywhere in the Rust code, also in `android_main`. An arm64 emulator does as well as a phone.

| To | Do |
|---|---|
| Run without the debugger | Press Ctrl+F5 |
| Debug what runs already | Start **Local Desktop: Attach to Running App** |
| Choose between several devices | Click the device in the status bar |
| Always be asked for the device | Write `"device": "pick"` into `.vscode/launch.json` |
| Read the logs | Run **Local Desktop: Show Logcat** |

You can attach to the app and to PRoot, but not to Linux programs: a process can only have one debugger, and theirs is PRoot. To see [what they do](/docs/developer/inside/running-linux-programs#looking-inside), ask PRoot.

In another editor, set rust-analyzer's target to `aarch64-linux-android`, or it ignores most of the code. For VS Code and Helix, the repository does that.

## Over Wi-Fi

For Android 11 and newer, with the phone and the computer in the same network:

1. On the phone, open **Developer options > Wireless debugging > Pair device with QR code**.
2. In VS Code, run **Pair Device over Wi-Fi (QR Code)** and scan the code.

For older phones, connect the cable once and run **Switch USB Device to Wi-Fi**.

## Device tools

They work from any shell:

```sh
node vscode-extension/bin/localdesktop.cjs app_start
node vscode-extension/bin/localdesktop.cjs logcat --since launch
node vscode-extension/bin/localdesktop.cjs tap --x 300 --y 500
```

| Tool | What it does |
|---|---|
| `devices`, `select_device`, `connect_device` | Lists devices, chooses one, connects over Wi-Fi |
| `doctor` | Checks what a build needs |
| `build_apk`, `install_apk` | Builds and installs |
| `app_start`, `app_stop`, `app_status` | Starts and stops the app, lists its processes |
| `logcat` | Only the lines of the app. [Linux apps print into files](/docs/developer/reading-the-logs#what-a-linux-app-prints) |
| `crash_report` | Crashes of Rust, native code and Java, with their lines in the code |
| `screenshot`, `screen_record` | A picture, also in `.localdesktop/screenshots/`, or an MP4 |
| `tap`, `swipe`, `mouse` | Coordinates are those of the last screenshot |
| `type_text`, `press_key` | ASCII only. Shortcuts such as `ctrl+alt+t` need Android 13 |
| `audio_status`, `audio_record` | Measures the sound: silence, gaps, clipping. Recording needs scrcpy |
| `shell`, `pull_file` | A command on the phone, a file from it |

`--json` prints JSON. With several devices, `--serial` or `ANDROID_SERIAL` chooses one, then the choice in the editor counts.

Without the extension, build the tools first:

```sh
pnpm -C vscode-extension install
pnpm -C vscode-extension run build
```

## With a coding agent

Claude Code and Cursor find the same tools by themselves, as an MCP server. For Codex, run this in the root of the repository:

```sh
codex mcp add localdesktop -- node "$PWD/vscode-extension/bin/localdesktop-mcp.cjs"
```

`AGENTS.md` tells agents how to use them.

## Working on the extension

It is in `vscode-extension/`, in TypeScript. Open that folder in VS Code and press F5 to try a change in a second window.

```sh
cd vscode-extension
pnpm install
pnpm test
pnpm run typecheck
pnpm run lint
```

A change on `main` is published to Open VSX.

The extension also shows releases and builds, publishes the website, and has a chat for maintainers. **Private channels of the chat are not secret:** GitHub only has them encrypted, but everybody with the extension can read them.

## When F5 fails

**`No arm64 lldb-server found in any Android NDK`:** the debugger needs a program from the NDK that runs on the phone. Install an NDK in Android Studio, under **SDK Tools > NDK (Side by side)**, or set `localdesktop.lldbServerPath` to the file. In an NDK, it is here:

```text
toolchains/llvm/prebuilt/<computer>/lib/clang/<version>/lib/linux/aarch64/lldb-server
```
