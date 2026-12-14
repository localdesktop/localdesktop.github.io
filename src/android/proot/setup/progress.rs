//! What the setup screen shows: the steps, the overall progress and the log.
//!
//! The screen is `assets/setup-progress.html`. It connects over a local WebSocket, gets the
//! whole state and the recent log on connect, then every change as it happens.

use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::net::TcpStream;
use std::path::Path;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use websocket::sync::Writer;
use websocket::OwnedMessage;

const LOG_BACKLOG: usize = 500;
/// Progress inside a step changes many times a second while downloading.
const STATE_INTERVAL: Duration = Duration::from_millis(120);

#[derive(Clone, Copy, PartialEq)]
enum Status {
    Pending,
    Active,
    Done,
    Failed,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Status::Pending => "pending",
            Status::Active => "active",
            Status::Done => "done",
            Status::Failed => "failed",
        }
    }
}

struct Step {
    title: &'static str,
    /// Expected duration in seconds, so a long step takes its share of the bar.
    weight: f64,
    status: Status,
    fraction: f64,
    detail: String,
}

struct Inner {
    steps: Vec<Step>,
    progress: f64,
    error: Option<String>,
    finished: bool,
    log: VecDeque<Value>,
    log_file: Option<File>,
    client: Option<Writer<TcpStream>>,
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
        if total > 0.0 {
            // A step's estimate can grow once its real size is known; the bar waits instead of
            // going back.
            self.progress = self.progress.max((done / total).min(1.0));
        }
        if self.finished {
            self.progress = 1.0;
        }
        json!({
            "type": "state",
            "progress": self.progress,
            "error": self.error,
            "finished": self.finished,
            "steps": self.steps.iter().map(|s| json!({
                "title": s.title,
                "status": s.status.name(),
                "fraction": s.fraction,
                "detail": s.detail,
            })).collect::<Vec<_>>(),
        })
    }

    fn send(&mut self, message: &Value) {
        if let Some(client) = self.client.as_mut() {
            if client
                .send_message(&OwnedMessage::Text(message.to_string()))
                .is_err()
            {
                log::info!("Setup screen disconnected");
                self.client = None;
            }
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
        self.send(&json!({ "type": "log", "lines": [line.clone()] }));
        self.log.push_back(line);
        if self.log.len() > LOG_BACKLOG {
            self.log.pop_front();
        }
    }
}

/// Shared by the setup thread, which reports, and the WebSocket server, which forwards.
#[derive(Clone)]
pub struct Reporter {
    inner: Arc<Mutex<Inner>>,
    retry: Arc<Mutex<Option<Sender<()>>>>,
}

impl Reporter {
    /// `steps` are the titles and expected seconds of the steps this run needs.
    pub fn new(steps: &[(&'static str, f64)], log_path: &Path) -> Self {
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
        Self {
            inner: Arc::new(Mutex::new(Inner {
                steps,
                progress: 0.0,
                error: None,
                finished: false,
                log: VecDeque::new(),
                log_file: File::create(log_path).ok(),
                client: None,
                last_state: None,
            })),
            retry: Arc::new(Mutex::new(None)),
        }
    }

    fn with<T>(&self, f: impl FnOnce(&mut Inner) -> T) -> T {
        f(&mut self.inner.lock().unwrap())
    }

    pub fn start(&self, step: usize) {
        self.with(|inner| {
            let s = &mut inner.steps[step];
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
            for s in inner.steps.iter_mut().filter(|s| s.status == Status::Active) {
                s.status = Status::Failed;
            }
            inner.error = Some(message);
            inner.send_state(false);
        });
    }

    pub fn finish(&self) {
        self.with(|inner| {
            for s in inner.steps.iter_mut() {
                s.status = Status::Done;
                s.fraction = 1.0;
                s.detail.clear();
            }
            inner.finished = true;
            inner.send_state(false);
        });
    }

    /// Blocks until the person taps "Try again", then clears the error.
    pub fn wait_for_retry(&self) {
        let (sender, receiver) = mpsc::channel();
        *self.retry.lock().unwrap() = Some(sender);
        let _ = receiver.recv();
        self.with(|inner| {
            inner.error = None;
            for s in inner.steps.iter_mut().filter(|s| s.status == Status::Failed) {
                s.status = Status::Pending;
                s.detail.clear();
            }
            inner.send_state(false);
        });
    }

    pub fn retry(&self) {
        if let Some(sender) = self.retry.lock().unwrap().take() {
            let _ = sender.send(());
        }
    }

    /// A setup screen connected: give it everything so far, then keep it updated.
    pub fn attach(&self, mut client: Writer<TcpStream>) {
        self.with(|inner| {
            let state = inner.state();
            let backlog = json!({ "type": "log", "lines": inner.log.iter().collect::<Vec<_>>() });
            let sent = [state, backlog].iter().all(|message| {
                client
                    .send_message(&OwnedMessage::Text(message.to_string()))
                    .is_ok()
            });
            if sent {
                inner.client = Some(client);
            }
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

pub fn time_left(seconds: f64) -> String {
    if !seconds.is_finite() || seconds > 6.0 * 3600.0 {
        return "a while left".to_string();
    }
    let seconds = seconds.ceil() as u64;
    match seconds {
        0..=9 => "a few seconds left".to_string(),
        10..=59 => format!("about {} s left", (seconds + 4) / 5 * 5),
        60..=5399 => format!("about {} min left", (seconds + 30) / 60),
        _ => format!("about {} h left", (seconds + 1800) / 3600),
    }
}

/// `12 of 150 MB, 3.1 MB/s, about 45 s left`
pub fn transfer(done: u64, total: u64, speed: f64) -> String {
    let mb = |bytes: u64| megabytes(bytes).trim_end_matches(" MB").to_string();
    let mut text = format!("{} of {}", mb(done.min(total)), megabytes(total));
    if speed > 0.0 {
        let left = total.saturating_sub(done) as f64 / speed;
        text += &format!(", {}/s, {}", megabytes(speed as u64), time_left(left));
    }
    text
}

/// Bytes done so far and how fast, for "12 of 150 MB, 3.1 MB/s, about 45 s left".
pub struct Meter {
    pub done: u64,
    mark: (Instant, u64),
    speed: f64,
}

impl Meter {
    pub fn new(done: u64) -> Self {
        Self {
            done,
            mark: (Instant::now(), done),
            speed: 0.0,
        }
    }

    pub fn set(&mut self, done: u64) {
        self.done = done;
        let elapsed = self.mark.0.elapsed().as_secs_f64();
        if elapsed >= 1.0 {
            let rate = done.saturating_sub(self.mark.1) as f64 / elapsed;
            self.speed = if self.speed == 0.0 {
                rate
            } else {
                self.speed * 0.7 + rate * 0.3
            };
            self.mark = (Instant::now(), done);
        }
    }

    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// `12 of 150 MB, 3.1 MB/s, about 45 s left`
    pub fn describe(&self, total: u64) -> String {
        transfer(self.done, total, self.speed)
    }
}
