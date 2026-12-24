//! The processes that apps consist of.

use std::{
    collections::HashMap,
    fs,
    iter::successors,
    thread,
    time::{Duration, Instant},
};

use rustix::param::clock_ticks_per_second;

/// What every process has in its environment that an app from the launcher or the dock started.
pub const TAG: &str = "LOCALDESKTOP_APP";

/// An app, and what it takes.
#[derive(Clone, Default)]
pub struct App {
    pub id: String,
    /// The processes that its windows belong to. Apps can share one.
    pub roots: Vec<i32>,
    /// In bytes.
    pub memory: u64,
    /// The part of a processor that it used lately.
    pub busy: Option<f32>,
    /// The seconds it used in all, and when that was.
    pub used: Option<(f32, Instant)>,
}

/// Of the process with this id, or nothing if it is gone.
fn read(id: i32, file: &str) -> String {
    let bytes = fs::read(format!("/proc/{id}/{file}")).unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The part of `/proc/ID/stat` after the name, which may contain anything.
fn stat(id: i32) -> Vec<u64> {
    let stat = read(id, "stat");
    let rest = stat.rsplit_once(')').map_or("", |it| it.1);
    let numbers = rest.split_whitespace().skip(1);
    numbers.map(|it| it.parse().unwrap_or_default()).collect()
}

fn ids() -> impl Iterator<Item = i32> {
    let folders = fs::read_dir("/proc").into_iter().flatten().flatten();
    folders.filter_map(|it| it.file_name().to_str()?.parse().ok())
}

/// The processes of each of these apps: those of its windows, those with its tag, and all that
/// these started. What another of the apps started belongs to that one.
fn find(apps: &[App]) -> Vec<Vec<i32>> {
    let parents: HashMap<_, _> = ids()
        .map(|id| (id, stat(id).first().map_or(0, |it| *it as i32)))
        .collect();
    let mut found = vec![Vec::new(); apps.len()];
    for id in parents.keys() {
        let mut above = successors(Some(*id), |it| parents.get(it).copied());
        let root = above.find(|id| apps.iter().any(|it| it.roots.contains(id)));
        let environment = read(*id, "environ");
        let mut all = environment.split('\0');
        let tag = all.find_map(|it| it.strip_prefix(TAG)?.strip_prefix('='));
        for (app, found) in apps.iter().zip(&mut found) {
            if root.map_or(tag == Some(&app.id), |it| app.roots.contains(&it)) {
                found.push(*id);
            }
        }
    }
    found
}

/// See what they take right now. This reads a lot.
pub fn measure(apps: &mut [App]) {
    let all = find(apps);
    for (app, processes) in apps.iter_mut().zip(all) {
        let mut ticks = 0;
        app.memory = 0;
        for id in processes {
            // Shared memory counts for each process in part.
            let rollup = read(id, "smaps_rollup");
            let part = rollup.lines().find_map(|it| it.strip_prefix("Pss:"));
            let part = part.and_then(|it| it.split_whitespace().next()?.parse::<u64>().ok());
            app.memory += part.unwrap_or_default() * 1024;
            ticks += stat(id).get(10..12).map_or(0, |it| it.iter().sum());
        }
        let (used, now) = (
            ticks as f32 / clock_ticks_per_second() as f32,
            Instant::now(),
        );
        app.busy = app
            .used
            .map(|(before, then)| (used - before).max(0.0) / (now - then).as_secs_f32());
        app.used = Some((used, now));
    }
}

/// The process that started this one.
pub fn parent(id: i32) -> Option<i32> {
    stat(id).first().map(|it| *it as i32).filter(|it| *it > 0)
}

/// End all that have this in their environment, such as "NAME=value", with some time to do so.
pub fn end_all(variable: &str) {
    for (seconds, signal) in [(0, libc::SIGTERM), (3, libc::SIGKILL)] {
        thread::sleep(Duration::from_secs(seconds));
        for id in ids() {
            if read(id, "environ").split('\0').any(|it| it == variable) {
                unsafe { libc::kill(id, signal) };
            }
        }
    }
}

/// End one of them right now.
pub fn end(app: &str, apps: &[App]) {
    let all = apps.iter().zip(find(apps));
    for id in all.filter(|it| it.0.id == app).flat_map(|it| it.1) {
        unsafe { libc::kill(id, libc::SIGKILL) };
    }
}
