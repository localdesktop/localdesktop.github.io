//! Asks the program of an extension, with a line of JSON for everything that is said.

use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    sync::{
        atomic::{AtomicI32, AtomicU32, Ordering},
        mpsc::{channel, sync_channel, Receiver, Sender, SyncSender, TryRecvError},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use egui::Context;
use rustix::fs::{mknodat, FileType, Mode, CWD};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{extension::Extension, Choice, Found, Verb, What};
use crate::android::desktop::{
    pictures::host_path,
    session::{self, quote},
};

/// How long it may take to answer.
const LONGEST: Duration = Duration::from_secs(5);
/// How long it may take to end.
const GRACE: Duration = Duration::from_secs(2);
/// Of a line, in bytes.
const MAX_LINE: u64 = 1 << 20;
/// A program waits while nobody reads this many answers.
const UNREAD: usize = 16;

#[derive(Serialize)]
#[serde(untagged)]
pub enum Request {
    Search {
        search: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        page: Option<String>,
    },
    Call {
        call: String,
    },
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Answer {
    /// That of the request.
    id: u32,
    pub items: Vec<Found>,
    /// Another part follows.
    more: bool,
    /// The items are in the right order.
    pub sorted: bool,
    pub say: Option<String>,
    pub error: Option<String>,
}

impl Answer {
    pub fn failed(error: impl ToString) -> Self {
        Self {
            error: Some(error.to_string()),
            ..Self::default()
        }
    }
}

pub struct Program {
    pub id: String,
    /// The first line it got.
    first: String,
    /// Without this it has no more input, and ends.
    requests: Sender<String>,
    answers: Receiver<Answer>,
    /// In Linux, or 0 while it doesn't run.
    process: Arc<AtomicI32>,
    asked: u32,
    /// Since when it says nothing about the last search.
    pub busy: Option<Instant>,
    /// Or it didn't answer in time.
    pub has_ended: bool,
    pub used: Instant,
}

fn first_line(extension: &Extension) -> String {
    json!({ "options": extension.answers }).to_string()
}

impl Program {
    /// From the shell of the session, like all apps, which has pipes with names to talk to it.
    pub fn start(ctx: &Context, extension: &Extension) -> io::Result<Self> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let pipes = ["in", "out"].map(|it| format!("/tmp/localdesktop-search-{number}.{it}"));
        let hosts = pipes.each_ref().map(|it| host_path(it));
        for host in &hosts {
            // Of a time before this one.
            let _ = fs::remove_file(host);
            mknodat(CWD, host, FileType::Fifo, Mode::from_raw_mode(0o600), 0)?;
        }
        let [input, output] = hosts;
        let script = format!("echo $$; exec {}", extension.run);
        session::run(&format!(
            "cd {}; exec sh -c {} <{} >{}",
            quote(&extension.path),
            quote(script),
            pipes[0],
            pipes[1],
        ));

        let first = first_line(extension);
        let (requests, lines) = channel::<String>();
        let _ = requests.send(first.clone());
        // Opening a pipe waits for the other end.
        thread::spawn(move || -> io::Result<()> {
            let mut to = File::options().write(true).open(&input)?;
            fs::remove_file(input)?;
            for line in lines {
                writeln!(to, "{line}")?;
            }
            Ok(())
        });
        let (sender, answers) = sync_channel(UNREAD);
        let process = Arc::new(AtomicI32::new(0));
        let (ctx, folder, running) = (ctx.clone(), extension.path.clone(), process.clone());
        thread::spawn(move || {
            let result = listen(&output, &folder, &running, &sender, &ctx);
            if let Err(error) = result {
                let _ = sender.send(Answer::failed(error));
            }
            drop(sender);
            ctx.request_repaint();
        });
        Ok(Self {
            id: extension.id.clone(),
            first,
            requests,
            answers,
            process,
            asked: 0,
            busy: None,
            has_ended: false,
            used: Instant::now(),
        })
    }

    /// It knows what the user filled in.
    pub fn is_ready_for(&self, extension: &Extension) -> bool {
        self.first == first_line(extension)
    }

    /// What it was asked until now is old.
    pub fn forget(&mut self) {
        self.asked += 1;
        self.busy = None;
    }

    pub fn ask(&mut self, request: &Request) {
        self.asked += 1;
        self.used = Instant::now();
        self.busy = Some(self.used);
        let mut line = json!(request);
        line["id"] = self.asked.into();
        let _ = self.requests.send(line.to_string());
    }

    /// Those to the last search, and what it has to say about others.
    pub fn answers(&mut self, ctx: &Context) -> Vec<Answer> {
        let mut answers = Vec::new();
        loop {
            match self.answers.try_recv() {
                Ok(answer) => {
                    let is_new = answer.id == self.asked || answer.id == 0;
                    let goes_on = !is_new || answer.more;
                    self.busy = self.busy.filter(|_| goes_on).map(|_| Instant::now());
                    if is_new {
                        answers.push(answer);
                    } else if answer.say.is_some() {
                        answers.push(Answer {
                            say: answer.say,
                            ..Answer::default()
                        });
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if self.busy.take().is_some() && answers.is_empty() {
                        answers.push(Answer::failed("It stopped working"));
                    }
                    self.has_ended = true;
                    break;
                }
            }
        }
        if let Some(since) = self.busy {
            let left = LONGEST.saturating_sub(since.elapsed());
            if left.is_zero() {
                self.has_ended = true;
                answers.push(Answer::failed("No answer"));
            } else {
                ctx.request_repaint_after(left);
            }
        }
        answers
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        // Its input ends with this. Some don't notice.
        self.requests = channel().0;
        let process = self.process.clone();
        thread::spawn(move || {
            thread::sleep(GRACE);
            let process = process.load(Ordering::Relaxed);
            if process > 1 {
                unsafe { libc::kill(process, libc::SIGKILL) };
            }
        });
    }
}

/// Until it ends.
fn listen(
    output: &Path,
    folder: &Path,
    process: &AtomicI32,
    sender: &SyncSender<Answer>,
    ctx: &Context,
) -> io::Result<()> {
    let mut from = BufReader::new(File::open(output)?);
    fs::remove_file(output)?;
    loop {
        let mut line = Vec::new();
        let size = (&mut from).take(MAX_LINE).read_until(b'\n', &mut line)?;
        if size == 0 {
            process.store(0, Ordering::Relaxed);
            return Ok(());
        }
        if size as u64 == MAX_LINE {
            return Err(io::Error::other("The answer is too long"));
        }
        if process.load(Ordering::Relaxed) == 0 {
            // The shell says it before it becomes the program.
            let id = String::from_utf8_lossy(&line);
            process.store(id.trim().parse().unwrap_or(1), Ordering::Relaxed);
            continue;
        }
        let answer = serde_json::from_slice(&line)
            .unwrap_or_else(|error| Answer::failed(format!("Not understood: {error}")));
        if sender.send(complete(answer, folder)).is_err() {
            return Ok(());
        }
        ctx.request_repaint();
    }
}

/// With what goes without saying, and files where they are.
fn complete(mut answer: Answer, folder: &Path) -> Answer {
    for item in &mut answer.items {
        item.icon = std::mem::take(&mut item.icon).within(folder);
        if item.actions.is_empty() {
            let title = What::Text(item.title.clone());
            item.actions = vec![Choice::new("Copy", Verb::Copy(title))];
        }
        for action in &mut item.actions {
            if let Verb::Paste(What::File { file }) | Verb::Copy(What::File { file }) =
                &mut action.verb
            {
                *file = folder.join(&file);
            }
        }
    }
    answer
}
