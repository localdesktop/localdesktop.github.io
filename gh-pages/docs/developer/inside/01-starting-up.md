---
title: Starting up
description: From the tap on the icon to the desktop, with the threads, the main loop, the setup page, and the calls between Rust and Java.
---

One loop in Rust draws, talks to the Linux apps and reads all input. Everything that takes time is on other threads, which send it events.

![Threads, and what they send each other](/img/inside/starting-up.svg)

## From the icon to Rust

Android opens its own `NativeActivity`. That loads our library and calls `on_create` in it, both named in `src/android/AndroidManifest.xml`. The crate [android-activity](https://github.com/rust-mobile/android-activity) then starts a thread for `android_main`, which goes through this once:

1. Sentry, which sends us errors and panics, and the logger.
2. `ApplicationContext`: the data folder and the folder of the native libraries.
3. Full screen.
4. `EventLoop`. From here on, other threads can send events.
5. `PolarBearApp`, where `setup` takes the setup page or the desktop.
6. `EventLoop::run`, which never returns.

## The main loop

Each turn takes one message from Android, then all input, then all events from other threads. `about_to_wait` does the work, and returns when to wake up at the latest. See [what else wakes it](/docs/developer/inside/drawing-the-desktop#asleep-unless-something-happens).

To send it something of your own, add a variant to `AppUserEvent`, handle it in `PolarBearApp::user_event`, and call this from any thread:

```rust
send_event(AppUserEvent::SetupFinished);
```

### Which thread runs what

| Thread | What |
|---|---|
| Android's main thread | The activity, everything in Java that touches a view, the WebView, the keyboard service |
| `android_main` | Compositor, shell, our own apps, all drawing |
| `stdio-to-logcat` | Copies what is printed to the log |
| Workers | Setup, login shell, sound, D-Bus, pictures, wireless display |

### Turning the screen

Android stretches the old picture until `onNativeWindowRedrawNeeded` returns. Ours, `on_redraw_needed`, returns once the main loop has painted a frame at the new size, or after 500 ms (`LONGEST_FRAME`). Android's animation stands still for as long.

## Setup or desktop

`PolarBearBackend` is one of two things: `WebView` with a page, or `Desktop`. After the installation, `SetupFinished` puts the desktop in the place of the page.

The page is in a dialog, because the window of the activity belongs to native code. It talks to the app through a `WebMessageChannel`. So there is no web server that other apps could reach, and the online manual in its frame can't listen.

| Android says | We |
|---|---|
| `InitWindow` | Show the page, or draw the desktop, start its session and play sound |
| `TerminateWindow` | Release held keys, let go of the window, pause the sound |
| `Destroy` | End the process |

With a [monitor or wireless display](/docs/developer/inside/using-other-screens), desktop and sound go on in the background.

## Java and Rust

**Rust calls Java** with `call_java`, or with `ask_java` for a method that returns a string:

```rust
call_java(&self.android_app, "SetupWebView", "show", |env| {
    Ok(vec![env.new_string(page)?.into()])
});
```

```java
public static void show(final Activity activity, final String page)
```

The method is static and gets the activity first. The rest can be ints, longs, booleans and strings. `with_activity` is for everything else, such as Android's own classes.

**Java calls Rust** through a `native` method. Its function in Rust is named after package, class and method, such as `Java_io_github_localdesktop_SetupWebView_nativeOnMessage`. The class needs `System.loadLibrary("localdesktop")` in a `static` block.

## Traps

- **Never block `android_main`.** Android's main thread waits for it whenever the app starts, pauses or loses its window, and then Android offers to close the app.
- **Never wait for Android's main thread on `android_main`.** It may be waiting for you. Let Java send an event.
- **Java runs on the thread that calls it.** Wrap what touches a view in `runOnUiThread`.
- **A wrong name or type in `call_java` is no compiler error.** Look for `Java failed at` in the log.
- **Don't keep a `JObject`** outside of the closure. It is freed at the end.
- **A native method must not panic**, or the whole process ends. Send an event and return.
- **`suspended()` must let go of the window before it returns.** Android takes it back right after.
- **Add to `configChanges` in the manifest what can change while the app runs.** For everything else Android starts the activity again, and all Linux programs end.
- **`SettingsActivity` is a process of its own.** It shares files with the desktop, but no variables, and has no logger.
- **Don't count on a clean exit.** Android ends the app without a word. Save before.

## Where to look

| File in `src/android/` | What |
|---|---|
| `main.rs` | `android_main`, Sentry, the logger |
| `app/event_loop.rs` | `on_create`, the loop, `send_event`, raw input |
| `app/build.rs`, `app/run.rs` | The two backends, and what they do with each event |
| `utils/ndk.rs` | `call_java`, `ask_java`, `with_activity` |
| `utils/settings.rs` | The native methods of `SettingsActivity` |
| `java/io/github/localdesktop/SetupWebView.java` | The dialog with the setup page |
