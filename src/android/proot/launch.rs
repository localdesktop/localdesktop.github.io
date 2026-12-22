use super::process::ArchProcess;
use crate::android::utils::application_context::get_application_context;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

static LAUNCH_RUNNING: AtomicBool = AtomicBool::new(false);

struct LaunchRunningGuard;

impl Drop for LaunchRunningGuard {
    fn drop(&mut self) {
        LAUNCH_RUNNING.store(false, Ordering::Release);
    }
}

pub fn launch() {
    if LAUNCH_RUNNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        log::info!("Skipping launch because the desktop session is already running");
        return;
    }

    thread::spawn(move || {
        let _guard = LaunchRunningGuard;

        let local_config = get_application_context().local_config;
        let username = local_config.user.username;

        // Clean up what the last session left: the files of display :1, and those of another user,
        // which this one can't overwrite. The excluded ones are the app's own.
        ArchProcess {
            command: format!(
                "rm -f /tmp/.X1-lock /tmp/.X11-unix/X1
                find /tmp -mindepth 1 -maxdepth 1 ! -user '{username}' ! -name 'wayland-0*' \\
                    ! -name localdesktop-output ! -name localdesktop-sound ! -name pulse -exec rm -rf {{}} +"
            ),
            user: None,
            log: None,
        }
        .run();

        ArchProcess {
            command: local_config.command.launch,
            user: Some(username),
            log: Some(Arc::new(|it| log::trace!("{}", it))),
        }
        .run();
    });
}
