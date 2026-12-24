//! Everything the user runs in Linux starts from one login shell, which lives as long as the app.

use std::{
    ffi::OsStr,
    io::{pipe, PipeWriter, Write},
    process::Stdio,
    sync::{Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use android_activity::AndroidApp;

use super::system;
use crate::android::{
    camera,
    proot::{
        account, apps, desktops,
        process::{arch, run_logged},
        setup::replace_known_key,
    },
};

static SHELL: Mutex<Option<PipeWriter>> = Mutex::new(None);

const BUS: &str = "
rm -f \"$XDG_RUNTIME_DIR/bus\" /tmp/.X*-lock /tmp/.X11-unix/X*
dbus-daemon --session --address=\"$DBUS_SESSION_BUS_ADDRESS\" --nofork --nopidfile &
";

/// What else every app relies on: an X server for those that don't know Wayland, again whenever
/// it crashes. The portal doesn't tell libadwaita the accent color, but GSettings does.
const SERVICES: &str = "
cd ~/.config && grep -qs '^\\[Colors:' kdeglobals && mv kdeglobals kdeglobals.plasma; cd
export ADW_DISABLE_PORTAL=1
while rm -f /tmp/.X0-lock /tmp/.X11-unix/X0; do xwayland-satellite :0; sleep 1; done &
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
        let mut command = arch("cd; exec sh -l", Some(&account));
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
        None => [BUS, SERVICES].concat(),
        Some(command) => format!(
            "ID={}\nDPI={:.0}\n{}{BUS}{command} </dev/null\nexit\n",
            desktop.id,
            scale * 96.0,
            desktops::TOOLS,
        ),
    };
    let _ = writer.write_all(script.as_bytes());
    *shell = Some(writer);
}

/// As one word of a shell command.
pub fn quote(text: impl AsRef<OsStr>) -> String {
    let text = text.as_ref().to_string_lossy();
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Run a shell command as the user, in the background.
pub fn run(command: &str) {
    let mut shell = SHELL.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(shell) = shell.as_mut() else {
        return log::error!("Nothing can run `{command}`: the session has ended");
    };
    if let Err(error) = shell.write_all(format!("{{ {command}\n}} </dev/null &\n").as_bytes()) {
        log::error!("Failed to run `{command}`: {error}");
    }
}
