//! Sizes and dates, as people write them.

use std::{mem::zeroed, ptr::null_mut};

use crate::android::desktop::system;

pub fn size(bytes: u64) -> String {
    let mut size = bytes as f64;
    let mut units = ["bytes", "KB", "MB", "GB", "TB"].into_iter();
    let mut unit = units.next().unwrap_or_default();
    while size >= 1000.0 {
        let Some(next) = units.next() else { break };
        (size, unit) = (size / 1000.0, next);
    }
    match unit {
        "bytes" => count(bytes as usize, "byte", "bytes"),
        _ if size < 10.0 => format!("{size:.1} {unit}"),
        _ => format!("{size:.0} {unit}"),
    }
}

pub fn count(number: usize, one: &str, many: &str) -> String {
    match number {
        1 => format!("1 {one}"),
        _ => format!("{number} {many}"),
    }
}

pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// From a date in UTC such as `2026-12-24T17:46:02.5Z`: seconds since 1970, or 0 if it isn't one.
pub fn seconds(date: &str) -> i64 {
    let numbers: Vec<i32> = date
        .split(['-', 'T', ':', '.', 'Z'])
        .map_while(|it| it.parse().ok())
        .collect();
    let [year, month, day, hour, minute, second, ..] = numbers[..] else {
        return 0;
    };
    unsafe {
        let mut date: libc::tm = zeroed();
        (date.tm_year, date.tm_mon, date.tm_mday) = (year - 1900, month - 1, day);
        (date.tm_hour, date.tm_min, date.tm_sec) = (hour, minute, second);
        libc::timegm(&mut date)
    }
}

/// In the time zone of the phone.
pub struct Date(pub libc::tm);

impl Date {
    /// `at` in seconds since 1970.
    pub fn new(at: i64) -> Self {
        unsafe {
            let mut date = zeroed();
            libc::localtime_r(&at, &mut date);
            Self(date)
        }
    }

    pub fn now() -> Self {
        Self::new(unsafe { libc::time(null_mut()) })
    }

    pub fn for_trash(&self) -> String {
        let it = &self.0;
        let (year, month) = (it.tm_year + 1900, it.tm_mon + 1);
        let (day, hour, minute, second) = (it.tm_mday, it.tm_hour, it.tm_min, it.tm_sec);
        format!("{year}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}")
    }

    /// The way the user's Android writes it.
    pub fn time(&self) -> String {
        let (hour, minute) = (self.0.tm_hour, self.0.tm_min);
        if system::state().is_some_and(|it| it.is_24_hour) {
            return format!("{hour:02}:{minute:02}");
        }
        let half = if hour < 12 { "AM" } else { "PM" };
        format!("{}:{minute:02} {half}", (hour + 11) % 12 + 1)
    }

    pub fn in_words(&self) -> String {
        let it = &self.0;
        let is_day = |date: &Self| (date.0.tm_year, date.0.tm_yday) == (it.tm_year, it.tm_yday);
        let now = Self::now();
        let time = self.time();
        if is_day(&now) {
            return format!("Today {time}");
        }
        if is_day(&Self::new(unsafe { libc::time(null_mut()) } - 24 * 60 * 60)) {
            return format!("Yesterday {time}");
        }
        let month = &MONTHS[it.tm_mon as usize % 12][..3];
        format!("{} {month} {}", it.tm_mday, it.tm_year + 1900)
    }
}
