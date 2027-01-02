//! Everything the user runs in Linux starts from one login shell, which lives as long as the app.

use std::{
    ffi::OsStr,
    fs::{remove_file, File},
    io::{copy, pipe, sink, PipeWriter, Read, Result, Write},
    os::unix::process::ExitStatusExt,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

use android_activity::AndroidApp;
use rustix::fs::{mknodat, FileType, Mode, CWD};

use super::{
    apps::files::keep_unsent, entries, language::Language, processes::TAG, settings::Settings,
    shell::Action, system,
};
use crate::android::{
    camera, controllers,
    proot::{
        account, apps, desktops,
        process::{arch, run_logged},
        setup::replace_known_key,
    },
};
use crate::core::config::arch_fs_root;

static SHELL: Mutex<Option<PipeWriter>> = Mutex::new(None);
static STARTED: AtomicBool = AtomicBool::new(false);
static KILLED: AtomicBool = AtomicBool::new(false);

/// Android ends the oldest processes of apps that have more of them, and the oldest is the session.
pub const LIMIT: usize = 32;

/// The bus of the apps, and what remembers the passphrases of SSH until the desktop ends.
const BUS: &str = "
rm -f \"$XDG_RUNTIME_DIR/bus\" \"$XDG_RUNTIME_DIR/ssh-agent\" /tmp/.X*-lock /tmp/.X11-unix/X*
dbus-daemon --session --address=\"$DBUS_SESSION_BUS_ADDRESS\" --nofork --nopidfile &
ssh-agent -D -a \"$XDG_RUNTIME_DIR/ssh-agent\" >/dev/null &
";

/// Only screen readers use what apps tell about themselves, which takes three processes.
/// Orca may be installed later.
const ACCESSIBILITY: &str = "
cat > \"$XDG_RUNTIME_DIR/dbus-1/services/org.a11y.Bus.service\" <<'END'
[D-BUS Service]
Name=org.a11y.Bus
Exec=/bin/sh -c \"[ -e /usr/bin/orca ] && exec /usr/lib/at-spi-bus-launcher\"
END
";

/// What else every app relies on: an X server for those that don't know Wayland, again whenever
/// it crashes. They start once it and our menus are there. The portal doesn't tell libadwaita the
/// accent color, but GSettings does.
const SERVICES: &str = "
cd ~/.config && grep -qs '^\\[Colors:' kdeglobals && mv kdeglobals kdeglobals.plasma; cd
export ADW_DISABLE_PORTAL=1
while rm -f /tmp/.X0-lock /tmp/.X11-unix/X0; do xwayland-satellite :0; sleep 1; done &
for i in $(seq 50); do
    [ -S /tmp/.X11-unix/X0 ] && dbus-send --session --print-reply --dest=org.freedesktop.DBus / \
        org.freedesktop.DBus.GetNameOwner string:com.canonical.AppMenu.Registrar && break
    sleep 0.1
done >/dev/null 2>&1
";

/// In bytes. Some apps print all the time.
const LONGEST_LOG: u64 = 1 << 20;

/// A desktop that ends this soon didn't start.
const TOO_SOON: Duration = Duration::from_secs(60);

/// `scale` is for a desktop other than ours, in pixels per point.
pub fn start(android_app: &AndroidApp, scale: f32) {
    let mut shell = SHELL.lock().unwrap_or_else(PoisonError::into_inner);
    if shell.is_some() {
        return;
    }
    let Some(account) = account::current() else {
        return log::error!("There is no user to start the desktop for");
    };
    let (commands, mut writer) = match pipe() {
        Ok(pipe) => pipe,
        Err(error) => {
            return log::error!("Failed to start the session: {error}");
        }
    };
    let desktop = desktops::chosen();
    let android_app = android_app.clone();
    thread::spawn(move || {
        camera::start(&android_app);
        controllers::start();
        let language = Language::of(&android_app, Settings::load().english_apps);
        apps::speak(&language.words);
        thread::spawn(|| {
            keep_unsent();
            replace_known_key();
            apps::start();
        });
        let language = language.script();
        let command = format!("cd; unset LANG; {language}exec sh -l");
        let mut command = arch(&command, Some(&account));
        command.stdin(Stdio::from(commands));
        let started = Instant::now();
        let result = run_logged(command, |line| log::debug!("{line}"));
        log::warn!("The session ended: {result:?}");
        let killed = result.is_ok_and(|it| it.signal() == Some(9));
        KILLED.store(killed, Ordering::Relaxed);
        SHELL.lock().unwrap_or_else(PoisonError::into_inner).take();
        if desktop.command.is_some() {
            if started.elapsed() < TOO_SOON {
                let _ = desktops::choose(desktops::DESKTOPS[0].id);
            }
            system::restart(&android_app);
        } else {
            // Android may have ended it.
            thread::sleep(Duration::from_secs(1));
            start(&android_app, scale);
        }
    });
    let script = match desktop.command {
        None => {
            // They wait until the session can start them.
            for entry in entries::autostart() {
                if let Action::Start { app, command } = entry.start(None) {
                    start_app(&app, &command);
                }
            }
            [ACCESSIBILITY, BUS, SERVICES].concat()
        }
        Some(command) => format!(
            "ID={}\nDPI={:.0}\n{}{BUS}{command} </dev/null\nexit\n",
            desktop.id,
            scale * 96.0,
            desktops::TOOLS,
        ),
    };
    let _ = writer.write_all(script.as_bytes());
    *shell = Some(writer);
    STARTED.store(true, Ordering::Relaxed);
}

/// Whether it started since the last call, for the first time or again.
pub fn has_started() -> bool {
    STARTED.swap(false, Ordering::Relaxed)
}

/// Whether Android ended the one before.
pub fn was_killed() -> bool {
    KILLED.swap(false, Ordering::Relaxed)
}

/// As one word of a shell command.
pub fn quote(text: impl AsRef<OsStr>) -> String {
    let text = text.as_ref().to_string_lossy();
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Where an app's output is, as a word of a shell command.
pub fn log_of(app: &str) -> String {
    format!("\"$XDG_RUNTIME_DIR\"/{}", quote(format!("{app}.log")))
}

/// Start an app. We hear of it if it fails within ten seconds or crashes: 129, 130 and 143 are the
/// signals that ask a program to end.
pub fn start_app(app: &str, command: &str) {
    let (tag, log) = (quote(app), log_of(app));
    let script = format!(
        "export {TAG}={tag}; START=$SECONDS
{{ {command}
}} >{log}.pipe 2>&1
CODE=$?
case $CODE in
  0|129|130|143) ;;
  *) [ $CODE -lt 128 ] && [ $((SECONDS - START)) -ge 10 ] ||
    dbus-send --session --type=method_call --dest=io.github.localdesktop \
      / io.github.localdesktop.Stopped string:{tag} int32:$CODE;;
esac"
    );
    let name = format!("{app}.log");
    thread::spawn(move || {
        if let Err(error) = run_with_log(&script, &name) {
            log::warn!("{name}: {error}");
        }
    });
}

/// Run this, and write what comes out of its pipe.
pub fn run_with_log(script: &str, name: &str) -> Result<()> {
    let user = account::current().map_or(0, |it| it.uid);
    let log = format!("{}/run/user/{user}/{name}", arch_fs_root());
    let pipe = format!("{log}.pipe");
    let _ = remove_file(&pipe);
    let made = mknodat(CWD, &pipe, FileType::Fifo, Mode::from(0o600), 0);
    run(script);
    made?;
    let mut from = File::open(pipe)?;
    let keep = || {
        let mut log = File::options().append(true).create(true).open(log)?;
        while copy(&mut (&from).take(LONGEST_LOG / 16), &mut log)? > 0 {
            if log.metadata()?.len() > LONGEST_LOG {
                log.set_len(0)?;
            }
        }
        Ok(())
    };
    let kept = keep();
    // Without a reader, printing would end the app.
    copy(&mut from, &mut sink())?;
    kept
}

/// Run a shell command as the user, in the background.
pub fn run(command: &str) {
    // One with a mistake doesn't end the shell of the session.
    tell(&format!("sh -c {} </dev/null &\n", quote(command)));
}

/// Use this language from now on.
pub fn speak(language: Language) {
    apps::speak(&language.words);
    thread::spawn(move || tell(&language.script()));
}

/// Let what starts from now on know what a package has put into the profile since the login.
pub fn read_profile() {
    tell(". /etc/profile\n");
}

fn tell(commands: &str) {
    let mut shell = SHELL.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(shell) = shell.as_mut() else {
        return log::error!("Nothing can run `{commands}`: the session has ended");
    };
    if let Err(error) = shell.write_all(commands.as_bytes()) {
        log::error!("Failed to run `{commands}`: {error}");
    }
}
