use crate::{
    android::{
        app::{build::PolarBearApp, event_loop::EventLoop},
        utils::{application_context::ApplicationContext, ndk::call_java},
    },
    core::config,
};
use android_activity::AndroidApp;
use sentry::integrations::log::{LogFilter, SentryLogger};
use std::panic::{catch_unwind, AssertUnwindSafe};

#[no_mangle]
fn android_main(android_app: AndroidApp) {
    // It only returns by a panic, which leaves things behind that can't be made twice, such as the
    // event sender. Opening the app again takes a new process.
    let _ = catch_unwind(AssertUnwindSafe(|| run(android_app)));
    std::process::abort();
}

fn run(android_app: AndroidApp) {
    std::env::set_var("RUST_BACKTRACE", "full");
    let _guard = sentry::init((
        config::SENTRY_DSN,
        sentry::ClientOptions {
            release: sentry::release_name!(),
            // Capture user IPs and potentially sensitive headers when using HTTP server integrations
            // see https://docs.sentry.io/platforms/rust/data-management/data-collected for more info
            send_default_pii: true,
            enable_logs: true,
            ..Default::default()
        },
    ));

    // alacritty_terminal logs every line that a terminal prints
    let quiet = android_logger::FilterBuilder::new()
        .parse("trace,alacritty_terminal=off")
        .build();
    let config = android_logger::Config::default().with_filter(quiet);

    // Wrap the Android logger with Sentry's logger
    let logger = SentryLogger::with_dest(android_logger::AndroidLogger::new(config)).filter(|md| {
        // How to use log::*() macros in this project:
        // - log::error!() for critical errors that maintainers should be NOTIFIED about via email
        // - log::trace!() for very detailed debugging information that need NOT to be captured with telemetry
        // - log::info!() for everything else, maintainers can check this with Sentry's Logs
        match md.level() {
            // Capture error records as Sentry events
            // These are grouped into issues, representing high-severity errors to act upon
            log::Level::Error => LogFilter::Event,
            // Ignore trace level records, as they're too verbose
            log::Level::Trace => LogFilter::Ignore,
            // Capture everything else as a log
            _ => LogFilter::Log,
        }
    });

    #[cfg(debug_assertions)] // Enable verbose logging in debug builds
    let log_level = log::LevelFilter::Trace;
    #[cfg(not(debug_assertions))]
    let log_level = log::LevelFilter::Info;
    if log::set_boxed_logger(Box::new(logger)).is_ok() {
        log::set_max_level(log_level);
    }

    ApplicationContext::build(&android_app);

    call_java(&android_app, "FullScreen", "enter", |_| Ok(vec![]));

    let event_loop = EventLoop::new(android_app.clone());

    // Phase 1: Setup
    let mut app = PolarBearApp::build(android_app);

    // Phase 2: Run
    event_loop.run(&mut app);
}
