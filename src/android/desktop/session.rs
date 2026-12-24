//! Everything the user runs in Linux starts from one login shell, which lives as long as the app.

use std::{
    ffi::OsStr,
    io::{pipe, PipeWriter, Write},
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

use android_activity::AndroidApp;

use super::{entries, language::Language, settings::Settings, shell::Action, system};
use crate::android::{
    camera,
    proot::{
        account, apps, desktops,
        process::{arch, run_logged},
        setup::replace_known_key,
    },
};

static SHELL: Mutex<Option<PipeWriter>> = Mutex::new(None);
static STARTED: AtomicBool = AtomicBool::new(false);

/// The bus of the apps, and what remembers the passphrases of SSH until the desktop ends.
const BUS: &str = "
rm -f \"$XDG_RUNTIME_DIR/bus\" \"$XDG_RUNTIME_DIR/ssh-agent\" /tmp/.X*-lock /tmp/.X11-unix/X*
dbus-daemon --session --address=\"$DBUS_SESSION_BUS_ADDRESS\" --nofork --nopidfile &
ssh-agent -D -a \"$XDG_RUNTIME_DIR/ssh-agent\" >/dev/null &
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
    thread::spawn(|| {
        replace_known_key();
        apps::install_picks();
    });
    thread::spawn(move || {
        camera::start(&android_app);
        let language = Language::of(&android_app, Settings::load().english_apps).script();
        let command = format!("cd; unset LANG; {language}exec sh -l");
        let mut command = arch(&command, Some(&account));
        command.stdin(Stdio::from(commands));
        let started = Instant::now();
        let result = run_logged(command, |line| log::debug!("{line}"));
        log::warn!("The session ended: {result:?}");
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
            let apps = entries::autostart();
            let commands = apps.iter().filter_map(|it| match it.start(None) {
                Action::Start { command, .. } => Some(in_background(&command)),
                _ => None,
            });
            [BUS, SERVICES].concat() + &commands.collect::<String>()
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

/// As one word of a shell command.
pub fn quote(text: impl AsRef<OsStr>) -> String {
    let text = text.as_ref().to_string_lossy();
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn in_background(command: &str) -> String {
    format!("{{ {command}\n}} </dev/null &\n")
}

/// Run a shell command as the user, in the background.
pub fn run(command: &str) {
    tell(&in_background(command));
}

/// Use this language from now on.
pub fn speak(language: Language) {
    thread::spawn(move || tell(&language.script()));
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
