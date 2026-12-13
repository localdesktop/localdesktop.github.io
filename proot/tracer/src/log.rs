//! Logging to stderr. Level 0 prints only errors, 1 warnings, 2 info, 3+ every trapped syscall.
//! Set with `-v N` or `LDPROOT_VERBOSE=N`.

use std::sync::atomic::{AtomicU8, Ordering};

static LEVEL: AtomicU8 = AtomicU8::new(0);

pub fn set_level(level: u8) {
    LEVEL.store(level, Ordering::Relaxed);
}

pub fn level() -> u8 {
    LEVEL.load(Ordering::Relaxed)
}

#[macro_export]
macro_rules! log {
    ($lvl:expr, $($arg:tt)*) => {
        if $crate::log::level() >= $lvl {
            eprintln!("proot: {}", format_args!($($arg)*));
        }
    };
}

#[macro_export]
macro_rules! error {
    ($($arg:tt)*) => { eprintln!("proot error: {}", format_args!($($arg)*)) };
}
