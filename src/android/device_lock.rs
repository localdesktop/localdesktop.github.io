//! Android finds out whether the phone's owner is there, by fingerprint, face or PIN: for sudo, and
//! for a new password.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, pipe, BufRead, BufReader, Write},
    iter,
    path::Path,
    sync::{
        atomic::{AtomicI32, Ordering},
        Mutex, MutexGuard, PoisonError,
    },
    thread,
};

use android_activity::AndroidApp;
use jni::{
    objects::JClass,
    sys::{jboolean, jint},
    JNIEnv,
};
use rustix::{
    event::{poll, PollFd, PollFlags},
    fs::{mknodat, FileType, Mode, CWD},
    io::retry_on_intr,
};

use super::{
    app::event_loop::{send_event, AppUserEvent},
    proot::{account::own, setup::write_file},
    utils::ndk::call_java,
};
use crate::core::config::arch_fs_root;

/// What waits for Android's answer, and its number.
type Question = (i32, Box<dyn FnOnce(bool) + Send>);

static ASKED: Mutex<Option<Question>> = Mutex::new(None);

fn asked() -> MutexGuard<'static, Option<Question>> {
    ASKED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Android's prompt needs the keys.
pub fn is_open() -> bool {
    asked().is_some()
}

/// Do `then` with the answer. `without` is that of a phone without a lock.
pub fn ask(
    android_app: &AndroidApp,
    title: &str,
    text: &str,
    without: bool,
    then: impl FnOnce(bool) + Send + 'static,
) -> i32 {
    static COUNT: AtomicI32 = AtomicI32::new(0);
    let number = COUNT.fetch_add(1, Ordering::Relaxed);
    // Only one fits on the screen.
    let before = asked().replace((number, Box::new(then)));
    // The prompt may get the release of what is held.
    send_event(AppUserEvent::ReleaseInput);
    if let Some((_, then)) = before {
        then(false);
    }
    call_java(android_app, "DeviceLock", "ask", |env| {
        Ok(vec![
            number.into(),
            env.new_string(title)?.into(),
            env.new_string(text)?.into(),
            without.into(),
        ])
    });
    number
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_DeviceLock_nativeOnAnswer(
    _env: JNIEnv,
    _class: JClass,
    number: jint,
    yes: jboolean,
) {
    let answered = asked().take_if(|it| it.0 == number);
    if let Some((_, then)) = answered {
        then(yes != 0);
    }
}

/// PAM runs it for sudo, as root: see `setup_sudo`. It writes its number and that of sudo, and gets
/// the answer on its descriptor 3. The user's programs can write there too: PRoot is no sandbox.
const ASK_FOR_SUDO: &str = r#"#!/bin/bash
# Written by Local Desktop, for sudo: Android finds out whether the phone's owner is there.
questions=/run/localdesktop/questions
# Someone is at the terminal, and didn't press Ctrl+C: sudo holds that back until this ends.
waits() {
    read -r _ _ _ _ group _ _ front _ < /proc/$PPID/stat
    [ "$group" = "$front" ] && grep -qs 'ShdPnd:.*[0189]$' /proc/$PPID/status
}
waits && [ -p $questions ] || exit 1
exec 3<> <(:)
echo $$ $PPID 1<> $questions
read -rt 0.5 answer <&3 || echo "Waiting for Android"
until [ "$answer" ]; do
    [ $SECONDS -lt 120 ] && waits || exit 1
    read -rt 0.5 answer <&3
done
[ "$answer" = yes ]
"#;

/// Answer `ASK_FOR_SUDO`, whatever desktop runs.
pub fn serve_sudo(android_app: &AndroidApp) {
    let questions = match open_questions() {
        Ok(questions) => questions,
        Err(error) => return log::warn!("sudo can't ask Android: {error}"),
    };
    let android_app = android_app.clone();
    thread::spawn(move || {
        let mut last = String::new();
        for line in BufReader::new(questions).lines().map_while(Result::ok) {
            let Some((asker, sudo)) = line.split_once(' ') else {
                continue;
            };
            let answer = OpenOptions::new()
                .write(true)
                .open(format!("/proc/{asker}/fd/3"));
            let Ok(mut answer) = answer else {
                continue;
            };
            // It asks again after a wrong password.
            let command = command(sudo).filter(|_| sudo != last);
            last = sudo.into();
            let (Some(command), Ok(gone), Ok((answered, answers))) =
                (command, answer.try_clone(), pipe())
            else {
                let _ = writeln!(answer, "no");
                continue;
            };
            let then = move |yes| {
                let _ = writeln!(answer, "{}", if yes { "yes" } else { "no" });
                drop(answers);
            };
            let number = ask(&android_app, "Unlock sudo", &command, false, then);
            // Until it has the answer, or ended without one. After Ctrl+Z it has it and doesn't end.
            let nothing = PollFlags::empty();
            let mut ends = [PollFd::new(&gone, nothing), PollFd::new(&answered, nothing)];
            let _ = retry_on_intr(|| poll(&mut ends, -1));
            if asked().take_if(|it| it.0 == number).is_some() {
                call_java(&android_app, "DeviceLock", "withdraw", |_| Ok(vec![]));
            }
        }
    });
}

fn open_questions() -> io::Result<File> {
    let folder = Path::new(arch_fs_root()).join("run/localdesktop");
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder)?;
    // Without an owner it would belong to everyone.
    own(&folder, 0o700, 0)?;
    write_file("run/localdesktop/ask-for-sudo", ASK_FOR_SUDO, 0o755);
    let path = folder.join("questions");
    mknodat(CWD, &path, FileType::Fifo, Mode::RUSR | Mode::WUSR, 0)?;
    // With both ends it neither waits for the first question here nor ends after it.
    OpenOptions::new().read(true).write(true).open(path)
}

/// What sudo is to do, unless it gets the password from a program.
fn command(sudo: &str) -> Option<String> {
    let line = fs::read(format!("/proc/{sudo}/cmdline")).ok()?;
    let line = String::from_utf8_lossy(&line);
    let (name, args) = line.split_once('\0')?;
    let mut options = args.split('\0');
    while let Some(option) = options.next().filter(|it| it.starts_with('-')) {
        if option == "--stdin" || !option.starts_with("--") && option.contains('S') {
            return None;
        }
        // The next word is the value of these.
        if option.len() == 2 && option.ends_with(|it| "CDRTUgprtu".contains(it)) {
            options.next();
        }
    }
    // Not the name itself: what starts sudo can write anything there.
    let name = if name.ends_with("sudoedit") {
        "sudoedit"
    } else {
        "sudo"
    };
    // Many spaces could push the rest off the screen.
    let words = args.split(|it: char| it.is_control() || it.is_whitespace());
    let words = iter::once(name).chain(words.filter(|it| !it.is_empty()));
    let mut command = words.collect::<Vec<_>>().join(" ");
    if let Some((end, _)) = command.char_indices().nth(200) {
        command.replace_range(end.., "…");
    }
    Some(command)
}
