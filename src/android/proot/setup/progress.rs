//! What the setup screen shows: the questions, the steps, the overall progress and the log.
//!
//! The screen is `assets/setup-progress.html`, shown by `SetupWebView`. Once it is open it gets the
//! whole state and the recent log, then every change as it happens. It sends [`Message`]s back.

use crate::android::{
    proot::{
        account,
        apps::APPS,
        desktops::{Desktop, DESKTOPS},
    },
    utils::ndk::call_java,
};
use android_activity::AndroidApp;
use jni::{
    objects::{JClass, JString},
    JNIEnv,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const LOG_BACKLOG: usize = 500;
/// Progress inside a step changes many times a second while downloading.
const STATE_INTERVAL: Duration = Duration::from_millis(120);

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Message {
    /// The screen is there, and knows nothing yet.
    Open,
    Retry,
    Desktop(String),
    Account {
        username: String,
        password: String,
    },
    Apps(Vec<String>),
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Pending,
    Active,
    Done,
    Failed,
}

#[derive(Serialize)]
struct Step {
    title: &'static str,
    /// Expected duration in seconds, so a long step takes its share of the bar.
    #[serde(skip)]
    weight: f64,
    status: Status,
    #[serde(skip)]
    fraction: f64,
    detail: String,
}

struct Inner {
    android_app: AndroidApp,
    /// The screen is there, and knows all there was before it opened.
    is_open: bool,
    steps: Vec<Step>,
    progress: f64,
    desktop: Option<&'static Desktop>,
    /// While the account form is open: what was wrong with the last answer, or nothing.
    form: Option<String>,
    /// The name and password from the form, until the user is made. They are only ever here.
    account: Option<(String, String)>,
    /// The picked apps, or nothing until that is answered.
    apps: Option<Vec<String>>,
    /// There is an answer that nobody has taken yet.
    answered: bool,
    error: Option<String>,
    finished: bool,
    log: VecDeque<Value>,
    log_file: Option<File>,
    last_state: Option<Instant>,
}

impl Inner {
    fn state(&mut self) -> Value {
        let total: f64 = self.steps.iter().map(|s| s.weight).sum();
        let done: f64 = self
            .steps
            .iter()
            .map(|s| match s.status {
                Status::Done => s.weight,
                Status::Active | Status::Failed => s.weight * s.fraction,
                Status::Pending => 0.0,
            })
            .sum();
        // A step's estimate can grow once its real size is known; the bar waits instead of going
        // back.
        self.progress = self.progress.max(done / total);
        json!({
            "progress": self.progress,
            "desktops": DESKTOPS,
            "desktop": self.desktop.map(|it| it.id),
            "form": self.form,
            "apps": self.apps.is_none().then_some(APPS),
            "error": self.error,
            "finished": self.finished,
            "steps": self.steps,
        })
    }

    fn retry(&mut self) {
        self.error = None;
        for s in self.steps.iter_mut().filter(|s| s.status == Status::Failed) {
            s.status = Status::Pending;
            s.detail.clear();
        }
    }

    fn send(&self, message: &Value) {
        if self.is_open {
            call_java(&self.android_app, "SetupWebView", "send", |env| {
                Ok(vec![env.new_string(message.to_string())?.into()])
            });
        }
    }

    fn send_state(&mut self, throttle: bool) {
        let now = Instant::now();
        if throttle
            && self
                .last_state
                .is_some_and(|last| now.duration_since(last) < STATE_INTERVAL)
        {
            return;
        }
        self.last_state = Some(now);
        let state = self.state();
        self.send(&state);
    }

    fn push_log(&mut self, text: &str, error: bool) {
        if error {
            log::warn!("Setup: {text}");
        } else {
            log::info!("Setup: {text}");
        }
        if let Some(file) = self.log_file.as_mut() {
            let _ = writeln!(file, "{}{text}", if error { "! " } else { "" });
        }
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or_default();
        let line = json!({ "time": time, "text": text, "error": error });
        self.send(&json!({ "lines": [line] }));
        self.log.push_back(line);
        if self.log.len() > LOG_BACKLOG {
            self.log.pop_front();
        }
    }
}

/// Shared by the setup thread, which reports, and the screen, which asks and answers.
pub struct Reporter {
    inner: Mutex<Inner>,
    /// The screen sent something the setup thread waits for.
    received: Condvar,
}

static REPORTER: OnceLock<Reporter> = OnceLock::new();

/// The setup screen sent a [`Message`].
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_SetupWebView_nativeOnMessage(
    mut env: JNIEnv,
    _class: JClass,
    message: JString,
) {
    if let (Some(reporter), Ok(message)) = (REPORTER.get(), env.get_string(&message)) {
        reporter.receive(&String::from(message));
    }
}

impl Reporter {
    /// `steps` are the titles and expected seconds of the steps this run needs. The desktop and
    /// the apps are only asked for together with the account.
    pub fn create(
        android_app: AndroidApp,
        steps: &[(&'static str, f64)],
        desktop: Option<&'static Desktop>,
        needs_account: bool,
        log_path: &Path,
    ) -> &'static Self {
        let steps = steps
            .iter()
            .map(|&(title, weight)| Step {
                title,
                weight,
                status: Status::Pending,
                fraction: 0.0,
                detail: String::new(),
            })
            .collect();
        REPORTER.get_or_init(|| Self {
            inner: Mutex::new(Inner {
                android_app,
                is_open: false,
                steps,
                progress: 0.0,
                desktop,
                form: needs_account.then(String::new),
                account: None,
                apps: (!needs_account).then(Vec::new),
                answered: false,
                error: None,
                finished: false,
                log: VecDeque::new(),
                log_file: File::create(log_path).ok(),
                last_state: None,
            }),
            received: Condvar::new(),
        })
    }

    fn with<T>(&self, f: impl FnOnce(&mut Inner) -> T) -> T {
        f(&mut self.inner.lock().unwrap())
    }

    pub fn android_app(&self) -> AndroidApp {
        self.with(|inner| inner.android_app.clone())
    }

    pub fn start(&self, step: usize) {
        self.with(|inner| {
            let s = &mut inner.steps[step];
            if s.status == Status::Done {
                // There is more to do than the bar knew.
                inner.progress = 0.0;
            }
            s.status = Status::Active;
            s.fraction = 0.0;
            s.detail.clear();
            inner.send_state(false);
        });
    }

    pub fn update(&self, step: usize, fraction: f64, detail: impl Into<String>) {
        let detail = detail.into();
        self.with(|inner| {
            let s = &mut inner.steps[step];
            s.fraction = fraction.clamp(0.0, 1.0);
            s.detail = detail;
            inner.send_state(true);
        });
    }

    pub fn set_weight(&self, step: usize, weight: f64) {
        self.with(|inner| inner.steps[step].weight = weight);
    }

    pub fn done(&self, step: usize) {
        self.with(|inner| {
            let s = &mut inner.steps[step];
            s.status = Status::Done;
            s.fraction = 1.0;
            s.detail.clear();
            inner.send_state(false);
        });
    }

    pub fn log(&self, text: impl AsRef<str>) {
        self.with(|inner| inner.push_log(text.as_ref(), false));
    }

    pub fn error(&self, text: impl AsRef<str>) {
        self.with(|inner| inner.push_log(text.as_ref(), true));
    }

    pub fn fail(&self, message: impl Into<String>) {
        let message = message.into();
        self.with(|inner| {
            inner.push_log(&message, true);
            for s in inner
                .steps
                .iter_mut()
                .filter(|s| s.status == Status::Active)
            {
                s.status = Status::Failed;
            }
            inner.error = Some(message);
            inner.send_state(false);
        });
    }

    pub fn finish(&self) {
        self.with(|inner| {
            inner.finished = true;
            inner.send_state(false);
        });
    }

    fn receive(&self, message: &str) {
        self.with(|inner| {
            match serde_json::from_str(message) {
                Ok(Message::Open) => {
                    inner.is_open = true;
                    inner.send(&json!({ "lines": inner.log }));
                }
                Ok(Message::Retry) => inner.retry(),
                // After an error too: the packages of the last choice may be the problem.
                Ok(Message::Desktop(id)) if inner.form.is_some() || inner.error.is_some() => {
                    inner.desktop = DESKTOPS.iter().find(|it| it.id == id);
                    inner.answered = true;
                    inner.retry();
                }
                Ok(Message::Account { username, password }) if inner.form.is_some() => {
                    let problem = account::check_name(&username)
                        .and_then(|_| account::check_password(&password))
                        .err();
                    inner.form = problem.map(str::to_string);
                    if problem.is_none() {
                        inner.account = Some((username, password));
                        inner.answered = true;
                    }
                }
                Ok(Message::Apps(ids)) if inner.apps.is_none() => {
                    inner.apps = Some(ids);
                    inner.answered = true;
                }
                _ => return,
            }
            inner.send_state(false);
            self.received.notify_all();
        });
    }

    /// Blocks until the person taps "Try again".
    pub fn wait_for_retry(&self) {
        let inner = self.inner.lock().unwrap();
        drop(
            self.received
                .wait_while(inner, |inner| inner.error.is_some()),
        );
    }

    /// Blocks until there is an answer that wasn't there the last time.
    pub fn wait_for_answer(&self) {
        let inner = self.inner.lock().unwrap();
        let inner = self.received.wait_while(inner, |inner| !inner.answered);
        inner.unwrap().answered = false;
    }

    pub fn desktop(&self) -> Option<&'static Desktop> {
        self.with(|inner| inner.desktop)
    }

    pub fn apps(&self) -> Option<Vec<String>> {
        self.with(|inner| inner.apps.clone())
    }

    /// The name and password, once.
    pub fn take_account(&self) -> Option<(String, String)> {
        self.with(|inner| inner.account.take())
    }

    /// Opens the account form again, because Linux refused the last answer.
    pub fn refuse_account(&self, problem: String) {
        self.with(|inner| {
            inner.form = Some(problem);
            inner.send_state(false);
        });
    }
}

pub fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb < 10.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{mb:.0} MB")
    }
}

fn time_left(seconds: f64) -> String {
    if seconds > 6.0 * 3600.0 {
        return "a while left".to_string();
    }
    let seconds = seconds.ceil() as u64;
    match seconds {
        0..=9 => "a few seconds left".to_string(),
        10..=59 => format!("{} s left", (seconds + 4) / 5 * 5),
        60..=5399 => format!("{} min left", (seconds + 30) / 60),
        _ => format!("{} h left", (seconds + 1800) / 3600),
    }
}

/// Bytes done so far, and how fast.
#[derive(Default)]
pub struct Meter {
    pub done: u64,
    /// When there were how many.
    mark: Option<(Instant, u64)>,
    speed: f64,
}

impl Meter {
    pub fn set(&mut self, done: u64) {
        self.done = done;
        let (since, before) = *self.mark.get_or_insert_with(|| (Instant::now(), done));
        let elapsed = since.elapsed().as_secs_f64();
        if elapsed >= 1.0 {
            let rate = done.saturating_sub(before) as f64 / elapsed;
            self.speed = if self.speed == 0.0 {
                rate
            } else {
                self.speed * 0.7 + rate * 0.3
            };
            self.mark = Some((Instant::now(), done));
        }
    }

    /// `12 of 150 MB, 3.1 MB/s, 45 s left`
    pub fn describe(&self, total: u64) -> String {
        let done = megabytes(self.done.min(total));
        let done = done.trim_end_matches(" MB");
        let mut text = format!("{done} of {}", megabytes(total));
        if self.speed >= 50_000.0 {
            let left = total.saturating_sub(self.done) as f64 / self.speed;
            let speed = megabytes(self.speed as u64);
            text += &format!(", {speed}/s, {}", time_left(left));
        }
        text
    }
}
