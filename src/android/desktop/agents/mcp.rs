//! The connection to an agent: the Model Context Protocol, as lines of JSON through two pipes.

use std::{
    collections::VecDeque,
    fs::{create_dir_all, remove_dir_all, File, OpenOptions},
    io::{BufRead, BufReader, Error, ErrorKind, Read, Result, Write},
    os::unix::fs::OpenOptionsExt,
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use super::{
    tools::{Pictures, INSTRUCTIONS},
    Answer, Ask, Place, Wish,
};
use crate::android::{
    app::event_loop::{send_event, AppUserEvent},
    proot::account,
    sound::create_fifo,
};
use crate::core::config::arch_fs_root;

/// The newest one has no `initialize`: each request says who asks.
const MODERN: &str = "2026-07-28";
const LEGACY: &str = "2025-11-25";
const META: &str = "io.modelcontextprotocol/";
/// Of a line, in bytes.
const LONGEST: u64 = 1 << 20;
/// How many requests may wait. It takes no more from an agent that doesn't read the answers.
const WAITING: usize = 32;
/// Codex gives up after 60 seconds.
const PATIENCE: Duration = Duration::from_secs(45);

/// What reaches the thread of a connection.
#[derive(Debug)]
pub enum Message {
    Line(Value),
    Answer(Answer),
    /// The agent is gone.
    Gone,
}

/// Why a call ends early.
pub enum Stop {
    /// Nobody waits for its answer.
    Cancelled,
    Failed(String),
}

pub struct Connection {
    pub(super) id: u32,
    /// The process that connected.
    process: i32,
    /// The desktop knows its name.
    is_known: bool,
    /// It began with `initialize`.
    is_legacy: bool,
    to_agent: File,
    inbox: Receiver<Message>,
    pub(super) answers: SyncSender<Message>,
    /// What came during a call.
    queue: VecDeque<Value>,
    is_gone: bool,
    /// The id of the call that runs, and until when it may.
    call: Value,
    pub(super) until: Instant,
    pub(super) pictures: Pictures,
    /// How many programs it started, and the one whose window it waits for.
    pub(super) programs: usize,
    pub(super) opening: Option<usize>,
}

/// The name of an agent's folder in the one for sockets, and of its own screen.
pub fn name(id: u32) -> String {
    format!("agent.{id}")
}

/// Where Linux sees that folder.
pub fn folder(id: u32) -> String {
    let user = account::current().map_or(0, |it| it.uid);
    format!("/run/user/{user}/{}", name(id))
}

/// Make the pipes for this process, and return their folder.
pub fn connect(process: i32) -> Result<String> {
    static LAST: AtomicU32 = AtomicU32::new(0);
    let id = LAST.fetch_add(1, Ordering::Relaxed) + 1;
    let folder = folder(id);
    let path = format!("{}{folder}", arch_fs_root());
    let _ = remove_dir_all(&path);
    create_dir_all(&path)?;
    for pipe in ["in", "out"] {
        create_fifo(&format!("{path}/{pipe}"))?;
    }
    thread::spawn(move || {
        match Connection::open(id, process, &path) {
            Ok(mut connection) => connection.serve(),
            Err(error) => log::warn!("An agent didn't connect: {error}"),
        }
        send_event(AppUserEvent::Agent(id, Ask::Leave));
    });
    Ok(folder)
}

impl Connection {
    fn open(id: u32, process: i32, path: &str) -> Result<Self> {
        let pipe = |name: &str, options: &mut OpenOptions| {
            let options = options.custom_flags(libc::O_NONBLOCK);
            options.open(format!("{path}/{name}"))
        };
        let from_agent = pipe("in", File::options().read(true))?;
        // This fails until the script reads. Before that, it opens the other pipe.
        let open = || pipe("out", File::options().write(true));
        let tries = (0..100).find_map(|_| {
            open()
                .inspect_err(|_| thread::sleep(Duration::from_millis(100)))
                .ok()
        });
        let to_agent = tries.ok_or(Error::from(ErrorKind::TimedOut))?;
        for file in [&from_agent, &to_agent] {
            rustix::fs::fcntl_setfl(file, rustix::fs::OFlags::empty())?;
        }
        let (answers, inbox) = sync_channel(WAITING);
        let lines = answers.clone();
        thread::spawn(move || {
            let mut from = BufReader::new(from_agent);
            let mut line = Vec::new();
            loop {
                line.clear();
                let read = (&mut from).take(LONGEST).read_until(b'\n', &mut line);
                if !read.is_ok_and(|_| line.ends_with(b"\n")) {
                    break;
                }
                // Those that are no JSON are `null`.
                let line = serde_json::from_slice(&line).unwrap_or_default();
                if lines.send(Message::Line(line)).is_err() {
                    return;
                }
            }
            let _ = lines.send(Message::Gone);
        });
        Ok(Self {
            id,
            process,
            is_known: false,
            is_legacy: false,
            to_agent,
            inbox,
            answers,
            queue: VecDeque::new(),
            is_gone: false,
            call: Value::Null,
            until: Instant::now(),
            pictures: Pictures::default(),
            programs: 0,
            opening: None,
        })
    }

    fn serve(&mut self) {
        while !self.is_gone {
            let line = match self.queue.pop_front() {
                Some(line) => line,
                None => match self.inbox.recv() {
                    Ok(Message::Line(line)) => line,
                    Ok(Message::Answer(_)) => continue,
                    Ok(Message::Gone) | Err(_) => return,
                },
            };
            let Some(mut answer) = self.answer(&line) else {
                continue;
            };
            answer["jsonrpc"] = "2.0".into();
            answer["id"] = line["id"].clone();
            if writeln!(self.to_agent, "{answer}").is_err() {
                return;
            }
        }
    }

    /// Notifications get none, and neither do calls that were cancelled.
    fn answer(&mut self, line: &Value) -> Option<Value> {
        let problem =
            |code: i32, text: &str| Some(json!({"error": {"code": code, "message": text}}));
        let Some(method) = line["method"].as_str() else {
            return match line {
                Value::Null => problem(-32700, "This is no JSON"),
                // It answers something that we never asked.
                Value::Object(_) => None,
                _ => problem(-32600, "One request at a time, please"),
            };
        };
        line.get("id")?;
        let params = &line["params"];
        let meta = |name: &str| &params["_meta"][format!("{META}{name}")];
        if method == "initialize" {
            self.is_legacy = true;
            self.meet(&params["clientInfo"]);
            // These are dates.
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let version = if ("2024"..=LEGACY).contains(&asked) {
                asked
            } else {
                LEGACY
            };
            return Some(json!({"result": {
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": server(),
                "instructions": INSTRUCTIONS,
            }}));
        }
        if !self.is_legacy {
            let Some(version) = meta("protocolVersion").as_str() else {
                return problem(-32602, "`_meta` has no protocol version");
            };
            if version != MODERN {
                return Some(json!({"error": {
                    "code": -32022,
                    "message": "Unsupported protocol version",
                    "data": {"supported": [MODERN, LEGACY], "requested": version},
                }}));
            }
            if !meta("clientCapabilities").is_object() {
                return problem(-32602, "`_meta` has no client capabilities");
            }
            self.meet(meta("clientInfo"));
        }
        let mut result = match method {
            "server/discover" => json!({
                "supportedVersions": [MODERN, LEGACY],
                "capabilities": {"tools": {}},
                "instructions": INSTRUCTIONS,
                "ttlMs": 3_600_000,
                "cacheScope": "public",
            }),
            "tools/list" => json!({
                "tools": super::tools::list(),
                "ttlMs": 3_600_000,
                "cacheScope": "public",
            }),
            "tools/call" => {
                (self.call, self.until) = (line["id"].clone(), Instant::now() + PATIENCE);
                let name = params["name"].as_str().unwrap_or_default();
                let arguments = match &params["arguments"] {
                    Value::Null => json!({}),
                    arguments => arguments.clone(),
                };
                let outcome = self.run(name, arguments);
                self.end();
                match outcome {
                    Ok(Some(outcome)) => outcome.into(),
                    Ok(None) => return problem(-32602, &format!("Unknown tool: {name}")),
                    Err(Stop::Failed(why)) => json!({
                        "content": [{"type": "text", "text": why}],
                        "isError": true,
                    }),
                    Err(Stop::Cancelled) => return None,
                }
            }
            "ping" => json!({}),
            _ => return problem(-32601, &format!("There is no method {method}")),
        };
        if !self.is_legacy {
            result["resultType"] = "complete".into();
            result["_meta"] = json!({format!("{META}serverInfo"): server()});
        }
        Some(json!({"result": result}))
    }

    /// It keeps its first name, which the user may have said yes to.
    fn meet(&mut self, info: &Value) {
        if std::mem::replace(&mut self.is_known, true) {
            return;
        }
        let name = ["title", "name"].iter().find_map(|it| info[*it].as_str());
        let name = name.unwrap_or_default().replace(char::is_control, " ");
        let mut name: String = name.trim().chars().take(40).collect();
        if name.is_empty() {
            name = "Unknown program".into();
        }
        let ask = Ask::Meet(name, self.process, self.answers.clone());
        send_event(AppUserEvent::Agent(self.id, ask));
    }

    /// Ask the main thread for something, and wait for its answer.
    pub fn ask(&mut self, screen: Place, wish: Wish) -> std::result::Result<Answer, Stop> {
        send_event(AppUserEvent::Agent(self.id, Ask::On(screen, wish)));
        self.hear()
    }

    pub fn hear(&mut self) -> std::result::Result<Answer, Stop> {
        match self.wait(self.until)? {
            Some(Answer::No(why)) => Err(Stop::Failed(why)),
            Some(answer) => Ok(answer),
            None => Err(Stop::Failed(format!(
                "Stopped after {} seconds. Look again.",
                PATIENCE.as_secs()
            ))),
        }
    }

    /// Wait for an answer until then. Calls that come meanwhile wait for their turn.
    pub fn wait(&mut self, until: Instant) -> std::result::Result<Option<Answer>, Stop> {
        loop {
            let rest = until.saturating_duration_since(Instant::now());
            match self.inbox.recv_timeout(rest) {
                Ok(Message::Answer(Answer::Ended(it))) if self.opening != Some(it) => {}
                Ok(Message::Answer(answer)) => return Ok(Some(answer)),
                Ok(Message::Line(line)) if line["method"] == "notifications/cancelled" => {
                    let id = &line["params"]["requestId"];
                    if *id == self.call {
                        return Err(Stop::Cancelled);
                    }
                    self.queue.retain(|it| it["id"] != *id);
                }
                Ok(Message::Line(line)) if self.queue.len() < WAITING => self.queue.push_back(line),
                Ok(Message::Line(_) | Message::Gone) | Err(RecvTimeoutError::Disconnected) => {
                    self.is_gone = true;
                    return Err(Stop::Cancelled);
                }
                Err(RecvTimeoutError::Timeout) => return Ok(None),
            }
        }
    }

    /// The call is over: the desktop lets go of what it held. What it answered before that came too
    /// late.
    fn end(&mut self) {
        self.opening = None;
        send_event(AppUserEvent::Agent(self.id, Ask::End));
        let until = Instant::now() + PATIENCE;
        while !self.is_gone && !matches!(self.wait(until), Ok(Some(Answer::Over) | None)) {}
    }
}

fn server() -> Value {
    json!({"name": "desktop", "title": "Local Desktop", "version": env!("CARGO_PKG_VERSION")})
}
