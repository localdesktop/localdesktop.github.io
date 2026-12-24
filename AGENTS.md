# Notes for coding agents

Local Desktop is an Android app, written in Rust, that runs Arch Linux ARM in PRoot and shows its apps on a desktop of its own: Wayland compositor, shell and a few apps, all in the app's process. The developer manual lives in `gh-pages/docs/developer/`.

## Layout

| Path | What |
|---|---|
| `src/android/` | The app: `main.rs` (`android_main`), `app/` (main loop), `desktop/` (compositor, shell, search, our own apps), `proot/` (installing and starting Linux), and what Linux and Android share: sound, camera, files, printing, controllers, other screens (Java under `java/`). `06-understanding-the-architecture.md` in the developer manual has a map of the files |
| `src/android/AndroidManifest.xml`, `src/android/res/` | The Android manifest and resources. **The package name comes from the manifest's `package` attribute**; don't hard-code it |
| `src/bin/` | `build_docs` (PDF manuals) |
| `apk/` | `cargo apk`, our APK/AAB builder (alias in `.cargo/config.toml`, run it from the repository root). Packaging config (assets, proot) is `[package.metadata.android]` in `Cargo.toml` |
| `proot/` | Our PRoot in Rust (tracer and loader). `cargo apk` always builds it in release and packages it as `libproot_rs.so` and `libproot_rs_loader.so` |
| `gh-pages/` | Docusaurus website: `blog/`, `docs/user/`, `docs/developer/`, plus `bear-war/`, the game shown on the home page (CI builds it into `static/bear-war/`) |
| `vscode-extension/` | The "Local Desktop Dev" editor extension and the device tools described below |

## Build and run

- Build: `cargo apk` (debug) or `cargo apk --release`; `--aab` builds an App Bundle, `cargo apk run` also installs and starts the app, `cargo apk --help` lists the rest. Needs the `aarch64-linux-android` Rust target and the Android NDK; no JDK, Gradle or SDK.
- Output: `target/apk/<debug|release>/localdesktop.apk` (in cargo's target directory). Unstripped app library for symbols: `target/aarch64-linux-android/debug/liblocaldesktop.so`.
- `src/android/dex/classes.dex` is committed. After changing `src/android/java/`, `cargo apk` rebuilds it when a JDK and SDK build-tools are around (or run `cargo apk dex`); commit it with `sources.sha256`.
- Only arm64 devices are supported.
- **Never uninstall the app to fix a signature mismatch without asking.** Uninstalling deletes the Arch Linux rootfs in the app's data. `cargo apk run` refuses to.

## Device tools (MCP server and CLI)

The repository ships an MCP server with tools for the connected Android device. Claude Code reads `.mcp.json`, Cursor reads `.cursor/mcp.json`, and Codex needs `codex mcp add localdesktop -- node "$PWD/vscode-extension/bin/localdesktop-mcp.cjs"`. The same tools work from a shell: `node vscode-extension/bin/localdesktop.cjs <tool> --option value [--json]`. Both need either the Local Desktop Dev extension installed or `pnpm -C vscode-extension install && pnpm -C vscode-extension run build`.

| Tool | Use it to |
|---|---|
| `devices`, `select_device`, `connect_device`, `doctor` | See devices (USB, Wi‑Fi, emulator), choose one, connect over Wi‑Fi, check the toolchain |
| `build_apk`, `install_apk`, `app_start`, `app_stop`, `app_status` | Build, deploy, (re)start and inspect the app |
| `logcat` | Read the app's logs only (filtered by uid, so proot is included). `since: "launch"` returns everything since the last start |
| `crash_report` | Native crashes (symbolicated), Java crashes, ANRs and Rust panics |
| `screenshot` | See the screen. Returns an image; the full PNG is saved in `.localdesktop/screenshots/` |
| `tap`, `swipe`, `mouse`, `type_text`, `press_key` | Interact. Coordinates default to the **last screenshot's** pixel space. `type_text` is ASCII only; chords like `ctrl+alt+t` need Android 13+ |
| `audio_status`, `audio_record` | Is the sound server running, and is the app playing? Record N seconds (needs scrcpy) and get levels, silence, dropouts, clipping and the dominant frequency |
| `screen_record`, `shell`, `pull_file` | MP4 capture, `adb shell` (optionally `runAs` the app to read `files/arch/...`), copy files off the device |

Typical loop: `screenshot` → decide → `tap` / `type_text` / `press_key` → `screenshot` to confirm. For bugs: `app_start` (or `install_apk` first) → reproduce → `logcat since=launch` → `crash_report`.

Log tags: `RustStdoutStderr` (panics, proot and stderr of the session's shell, all at level Info, so `level=W` hides them), `localdesktop::…` (Rust `log` crate, module path truncated to 23 characters; also the setup and PulseAudio). Debug builds log at Trace. Linux apps from the dock and search don't print into the log but into `files/arch/run/user/<uid>/<app id>.log`: read it with `shell` and `runAs`.

The device is chosen in this order: the tool's `serial`, then `$ANDROID_SERIAL`, then the device selected in the editor (`.localdesktop/state.json`), then the only connected device. Everything under `.localdesktop/` is local scratch and gitignored.

## Working inside Local Desktop

If `$LOCALDESKTOP_PACKAGE` is set, you run in the app, and installing or stopping it ends you. Test a second one:

```sh
cargo apk run --package io.github.localdesktop.dev
scrcpy --new-display=1280x800 --start-app=io.github.localdesktop.dev
```

Run `scrcpy` with `open` of the server "desktop", then use `look` and `act`. For its logs, give the device tools its `package`.

## Pull requests

PRs to `main` need exactly one `release:*` label (`breaking`, `feature`, `bugfix`, `patch`, `improvement`, `optimisation`, or `docs` for no release). PRs that only touch `gh-pages/`, `vscode-extension/`, `.vscode/` or the agent config files are exempt. See `gh-pages/docs/developer/05-contributing.md`.
