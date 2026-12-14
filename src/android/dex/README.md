This directory stores the compiled Java classes, so `cargo apk` can package the app without a Java toolchain (for example in Termux).

`classes.dex` currently contains the Java classes in [`../java/io/github/localdesktop/`](../java/io/github/localdesktop/): the keyboard accessibility service, the prompt that asks before turning it on, the clipboard content provider, the setup WebView popup, the external display presentation with its trackpad controls, the Android keyboard on the phone's screen, the settings page in App info, and the wireless display encoder, foreground service, Quick Settings tile, and Opus audio encoder.

`sources.sha256` is the hash of the Java sources `classes.dex` was built from. When they change, `cargo apk` recompiles `classes.dex` if `javac` (a JDK) and the Android SDK's build-tools and platform are installed, and stops with a hint otherwise. To recompile it on demand:

```bash
cargo apk dex
```

Commit both files with the Java change.
