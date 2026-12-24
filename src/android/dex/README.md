This directory stores the compiled Java classes, so `cargo apk` can package the app without a Java toolchain (for example in Termux).

`classes.dex` contains the Java classes in [`../java/io/github/localdesktop/`](../java/io/github/localdesktop/).

`sources.sha256` is the hash of the Java sources `classes.dex` was built from. When they change, `cargo apk` recompiles `classes.dex` if `javac` (a JDK) and the Android SDK's build-tools and platform are installed, and stops with a hint otherwise. To recompile it on demand:

```bash
cargo apk dex
```

Commit both files with the Java change.
