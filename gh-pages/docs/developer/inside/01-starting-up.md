---
title: Starting up
description: From the tap on the icon to the desktop, with the threads, the main loop and how it sleeps, turning the screen, the background, and how Rust and Java call each other.
---

The desktop is one Android process with one main loop in Rust. That loop draws, talks to the Linux apps and reads your fingers, mouse and keyboard. This page follows it from the tap on the icon to the desktop, and shows what may run on which thread, because getting that wrong freezes the app.

## From the icon to Rust

An *activity* is a screen of an Android app, and always a Java class. Ours is Android's own `android.app.NativeActivity`: it loads a native library and hands it the window and the input. Which library, and which function in it, is in `src/android/AndroidManifest.xml`:

```xml
<meta-data android:name="android.app.lib_name" android:value="localdesktop" />
<meta-data android:name="android.app.func_name" android:value="on_create" />
```

`on_create` (`src/android/app/event_loop.rs`) passes the call on to the [android-activity](https://github.com/rust-mobile/android-activity) crate, which starts a new thread and calls our `android_main` (`src/android/main.rs`) on it. We only step in between to replace one callback, the one for [turning the screen](#turning-the-screen).

Two parts of the manifest are easy to break:

- **`configChanges`** lists what may change while the app runs: rotation, size, dark mode, language and more. Android destroys and recreates an activity for every change that is not on the list, and for us that ends the desktop with all its Linux programs.
- **`android:process=":settings"`** puts `SettingsActivity` in a process of its own, so the settings still open when the desktop is stuck. The two processes share files, but no variables. `android_main` never runs in the second one, so its native methods (`src/android/utils/settings.rs`) have no logger and no `ApplicationContext`.

## What android_main does

1. Start [Sentry](https://sentry.io), which reports errors and panics to us, and the logger.
2. Build the `ApplicationContext`: the data folder, the folder of the native libraries, and whether we may read all files of the phone.
3. Go full screen (`FullScreen.java`).
4. Create the `EventLoop`. From here on, other threads can send it events.
5. Build `PolarBearApp`. This is where `setup` in `src/android/proot/setup.rs` decides between the setup page and the desktop.
6. Run the loop. It never returns.

Steps 1 to 5 run before the loop reads anything from Android, so keep them short. Download, unpack or start Linux programs on another thread. The place where this is easy to forget is `apply_fixes` in `setup.rs`: it writes our settings into Linux, and once everything is installed it runs in step 5 of every start. For something slow, take the worker thread that starts the session (`desktop/session.rs`). The graphics drivers are unpacked there after an update.

A panic on this thread ends the whole process, on purpose. Some things, like the channel for events, are made once per process, so a second `android_main` in the same one would find them used up. Opening the app again starts a new process.

## Which thread runs what

![Android's main thread sends window changes and input to the android_main thread, worker threads send it events, and it hands work on views back and shows either the setup page or the desktop.](/img/inside/starting-up.svg)

| Thread | What runs there |
|---|---|
| Android's main thread | The activity's callbacks, everything in Java that touches a view, the WebView, the keyboard service |
| `android_main` | The main loop: the Wayland compositor, the shell (bar, dock, launcher and such), our own apps' windows, all drawing |
| `stdio-to-logcat` | Copies stdout and stderr to the logs |
| Workers | The setup, the login shell that starts the Linux apps, the sound, D-Bus (calls between Linux programs), pictures, the wireless display |

When the app starts, pauses, resumes, or gets or loses its window, Android's main thread stops **until our loop has seen it**. That gives two rules:

- **Never block `android_main`.** Not for a slow file, not for a Linux program, not for a lock that somebody holds for long. The desktop freezes, and as soon as the user leaves the app, Android's main thread waits too, and Android offers to close the app.
- **Never wait for Android's main thread from `android_main`.** It may be waiting for you at that moment, and then neither ever continues. If you need an answer from there, let Java send it as an event.

## The main loop

`src/android/app/event_loop.rs` sits directly on android-activity. It replaced winit, a library for windows on many systems, which on Android reported every pointer as a touch: we had to patch it just to use a mouse. Now we see whether it was a finger, a pen, a mouse or a touchpad, and decide ourselves which events go back to Android.

Each turn does the same things in the same order: take one message from Android, read all input, take all events from other threads, and then let the backend do its work (`about_to_wait`).

Input is read on every turn, not only when some was announced. android-activity announces input once, and then stays silent until somebody has read it, so one skipped read would leave the app deaf. Each event is answered with `Handled` or `Unhandled`. Unhandled means that Android does something with it: we answer that for the volume keys, but not for Back, which would leave the desktop. What happens with input afterwards is in [Handling windows and input](/docs/developer/inside/handling-windows-and-input).

Other threads, and Java, reach the loop through one function:

```rust
/// Tell the main loop something, from any thread.
pub fn send_event(event: AppUserEvent) {
    if let Some((events, waker)) = SENDER.get() {
        let _ = events.send(event);
        waker.wake();
    }
}
```

To add an event, add a variant to `AppUserEvent` and handle it in `PolarBearApp::user_event` (`src/android/app/run.rs`). While the setup page is open, every event except `SetupFinished` is dropped there.

## How it sleeps

A phone runs on a battery, so a desktop that shows a still picture must cost next to nothing. `about_to_wait` returns when the loop has to run again at the latest, and `None` means: not before something happens, such as a message from Android, a `send_event`, or a Linux app that writes to its Wayland socket. The [whole list](/docs/developer/inside/drawing-the-desktop#asleep-unless-something-happens) is in Drawing the desktop.

**Don't poll.** A timer that looks every 100 ms whether something changed keeps the processor awake all day. Wait on a worker thread and send an event. [Building a compositor](/docs/developer/wayland/building-a-compositor) explains why every Wayland compositor has such a loop.

## Turning the screen

When the window gets a new size, Android asks for a new picture (`onNativeWindowRedrawNeeded`), and goes on as soon as that callback returns. Until then it shows a picture of the old state, turned or stretched. The callback of android-activity returns before anything is drawn, so users would see the desktop jump. Ours waits:

```rust
unsafe extern "C" fn on_redraw_needed(_: *mut ANativeActivity, _: *mut ANativeWindow) {
    let (drawn, wait) = mpsc::channel();
    send_event(AppUserEvent::Redraw(drawn));
    let _ = wait.recv_timeout(LONGEST_FRAME);
}
```

This runs on Android's main thread. The main loop gets the sender, and drops it when the frame is painted, which ends the waiting. Before that, `Desktop::held_until` gives the Linux apps a moment to draw at their new size, so that no window appears half empty. `LONGEST_FRAME` is 500 ms, because Android's own animation stands still in the meantime. While the setup page is open, the event is dropped, and the sender with it, so nobody waits.

## Setup page or desktop

`PolarBearBackend` (`src/android/app/build.rs`) has two variants, and the app is always in one of them:

- **`WebView(page)`**: `setup-progress.html` while Linux is being installed, or `unsupported.html` if PRoot, which runs the Linux programs, doesn't work on this device.
- **`Desktop(desktop)`**: the compositor and the shell.

If Linux, the desktop's packages and the user's home are all there, the app goes straight to the desktop. Otherwise a worker thread installs what is missing, and at the end sends `SetupFinished`. The loop then builds the `Desktop`, puts it in place of the page and closes the page, all in the same process. If the app is in the background at that moment, drawing starts when the user comes back. [Setting up Linux](/docs/developer/inside/setting-up-linux) covers the installation itself.

The page is a WebView in a dialog (`SetupWebView.java`), because the activity's own window belongs to native code and shows no Android views. Page and app talk through a `WebMessageChannel`: Java keeps one end and gives the other one to the page. The page says `open`, and gets the log and the state so far. After that, every change is sent to it. So there is no local web server that other apps could connect to, and the online manual, which is shown in a frame inside the page, can't get at the channel.

## Background, back, and the end

| What Android says | What we do |
|---|---|
| `InitWindow` | `resumed()`: show the setup page, or draw the desktop to the window, start the login shell of the session if there is none, and play sound |
| `TerminateWindow` | `suspended()`: release held keys, let go of the window, pause the sound |
| `Destroy` | End the process with `_exit(0)` |

**`suspended()` must let go of the window before it returns.** Android's main thread waits for exactly that, and takes the window back right after.

In the background, our loop and the Linux programs keep running at first. They only stop drawing, since nobody tells them that a frame was shown. With an [external or wireless display](/docs/developer/inside/using-other-screens), the desktop goes on there, sound included.

Newer Android versions may freeze an app in the background, and every version may end it at any time without telling it. The Linux programs end with it. So never count on a clean exit: whatever must survive has to be on disk already, and what a killed run leaves behind is cleaned up at the next start. Only the wireless display asks Android to keep us, with a foreground service and its notification.

On `Destroy`, when the activity is closed, we end the process ourselves. Android would keep it for the next start, with old threads and global variables in it, and a new process is easier to get right.

## Calling Java from Rust

Rust reaches Java through JNI, Java's interface for native code. Two functions in `src/android/utils/ndk.rs` take care of its traps. `call_java` calls one of our static methods, and `with_activity` is for everything else, such as reading a value from Android:

```rust
call_java(&self.android_app, "SetupWebView", "show", |env| {
    Ok(vec![env.new_string(page)?.into()])
});
```

In Java this is `public static void show(final Activity activity, final String page)`. The activity always comes first, the other arguments can be ints, booleans and strings, and nothing comes back.

**The Java method runs on the thread that called it**, so mostly on `android_main`. Android only lets its main thread touch views, so wrap such code in `activity.runOnUiThread`, as `SetupWebView` does. It returns at once, and the work is done later.

What the two functions do for you:

- **Finding the class.** On a thread that native code started, JNI's `FindClass` only knows Android's own classes. `java_class` asks the activity's class loader, which also knows ours.
- **Freeing objects.** Java keeps every object that native code touched until the thread returns to Java. `android_main` never does, so each call gets a *local frame* that frees them at its end. Never keep a `JObject` outside the closure.
- **Clearing exceptions.** After a Java exception, the next JNI call would fail or end the app. They log `Java failed at <file>:<line>` with the place of your call, and clear it.

A misspelled method or a wrong type is no compiler error. You only see that warning in the logs, so look there first when a call does nothing.

## Calling Rust from Java

The Java class declares a `native` method, and Rust exports a function whose name spells out package, class and method, for example `Java_io_github_localdesktop_SetupWebView_nativeOnMessage`. `System.loadLibrary("localdesktop")` must have run before the first call, so put it in a `static` block of the class. `NativeActivity` has opened the library already, but without this line Java doesn't look for native methods in it.

Such a function runs on the thread that called it, often Android's main thread. It should send an event or fill a queue, and return. It also must not panic: a panic can't pass through Java, so it ends the whole process.

## Logs and crashes

```sh
node vscode-extension/bin/localdesktop.cjs app_start
node vscode-extension/bin/localdesktop.cjs logcat --since launch --level W
node vscode-extension/bin/localdesktop.cjs crash_report
```

- **`localdesktop::android..`** is the tag of our own `log` lines. Android's tags are short and the module's path is cut off, so write messages that say where they come from.
- **`RustStdoutStderr`** has everything printed to stdout and stderr, and the text of a panic. All of it has the level `I`, so `--level W` hides it. `crash_report` finds the panics.
- Debug builds log everything, release builds from `info` up.
- **`log::error!` becomes a Sentry event that notifies the maintainers**, from your debug build too, and so does a panic. Use it for bugs, and `log::warn!` for what can go wrong on a healthy phone.

[Reading the logs](/docs/developer/reading-the-logs) shows how to get them without these tools, and [Running and debugging](/docs/developer/running-and-debugging) how to attach a debugger.

## Where to look

| File | What |
|---|---|
| `src/android/AndroidManifest.xml` | The activities, services and permissions, and what `configChanges` covers |
| `src/android/main.rs` | `android_main`, Sentry and the logger |
| `src/android/app/event_loop.rs` | `on_create`, the main loop, `send_event`, `AppUserEvent`, raw input |
| `src/android/app/build.rs` | `PolarBearApp` and its two backends |
| `src/android/app/run.rs` | What happens on resume, suspend and each event |
| `src/android/utils/ndk.rs` | `call_java`, `with_activity`, `java_class` |
| `src/android/java/io/github/localdesktop/SetupWebView.java` | The dialog with the setup page, and its message channel |
| `src/android/desktop/mod.rs` | `Desktop::idle`, one turn of the desktop |
