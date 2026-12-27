//! Folders on servers. `rclone` speaks their protocols: one runs in Linux while they are in use, and
//! takes orders on a socket. Their paths are `/network/NAME/...`, and only Files knows them.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    path::{Component, Path, PathBuf},
    process::{Child, Stdio},
    sync::{
        mpsc::{Receiver, TryRecvError},
        Arc, Mutex, MutexGuard, PoisonError, Weak,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use egui::Context;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{
    connect::Address,
    folder::Tools,
    jobs::{name, numbered, FILE},
    linux::{is_android, Linux},
};
use crate::{android::proot::process::arch, core::config::arch_fs_root};

/// Above all servers.
pub const ROOT: &str = "/network";
/// Where rclone keeps them, below the user's home.
const CONFIG: &str = ".config/rclone/rclone.conf";
/// Our own line there: what the user typed.
pub const ADDRESS: &str = "address";
/// How soon it is noticed that nobody waits for an answer anymore.
const PAUSE: Duration = Duration::from_millis(100);
const START: Duration = Duration::from_secs(30);
/// For what has to be put right after something failed.
const TIDY: Duration = Duration::from_secs(5);
/// The next folder is probably on the same server.
const LINGER: Duration = Duration::from_secs(20);

static RUNNING: Mutex<Weak<Rclone>> = Mutex::new(Weak::new());
/// The servers that answered the last time.
static REACHED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn lock<T>(it: &Mutex<T>) -> MutexGuard<'_, T> {
    it.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The name of the server that a path is on, if it is on one.
pub fn server(path: &Path) -> Option<&str> {
    let mut names = path.strip_prefix(ROOT).ok()?.iter();
    names.next()?.to_str()
}

/// The folder that all others of a server are in.
pub fn top(server: &str) -> PathBuf {
    Path::new(ROOT).join(server)
}

pub fn is_reached(server: &str) -> bool {
    lock(&REACHED).iter().any(|it| it == server)
}

/// Those that rclone knows, each with its address if it was added here.
pub fn servers(linux: &Linux) -> Vec<(String, String)> {
    let config = linux.content(&linux.home.join(CONFIG));
    let config = fs::read_to_string(config).unwrap_or_default();
    let mut servers: Vec<(String, String)> = Vec::new();
    for line in config.lines().map(str::trim) {
        let name = line.strip_prefix('[').and_then(|it| it.strip_suffix(']'));
        if let Some(name) = name {
            servers.push((name.into(), String::new()));
        } else if let (Some(last), Some((key, value))) = (servers.last_mut(), line.split_once('='))
        {
            if key.trim() == ADDRESS {
                last.1 = value.trim().into();
            }
        }
    }
    servers
}

/// Whether the other end of this is still there.
pub fn is_open(it: &Receiver<()>) -> bool {
    it.try_recv() != Err(TryRecvError::Disconnected)
}

/// For names.
pub fn unique() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    format!("{:x}", now.unwrap_or_default().as_nanos())
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Problem {
    Cancelled,
    Missing,
    Forbidden,
    Full,
    Taken,
    /// To a folder elsewhere on the server.
    Link,
    Incomplete,
    Unreachable,
    Login,
    /// The server isn't the one it was.
    Key,
    Certificate,
    Rclone,
    Other,
}

impl Problem {
    /// From what rclone or ssh said. A file can have any of these words in its name, so a wrong
    /// answer here must only lead to a wrong text.
    pub fn read(status: u16, error: &str) -> Self {
        const SIGNS: [(Problem, &[&str]); 7] = [
            (
                Problem::Full,
                &["no space left", "insufficient storage", "quota"],
            ),
            (
                Problem::Key,
                &["host key mismatch", "host key verification failed"],
            ),
            (Problem::Certificate, &["x509:", "tls:"]),
            (
                Problem::Login,
                &[
                    "401 unauthorized",
                    "unable to authenticate",
                    "logon is invalid",
                    "logon failure",
                    "permission denied (",
                    "too many authentication failures",
                ],
            ),
            (
                Problem::Forbidden,
                &["permission denied", "access denied", "403 forbidden"],
            ),
            (
                Problem::Unreachable,
                &[
                    "dial tcp",
                    "no such host",
                    "could not resolve",
                    "refused",
                    "timeout",
                    "timed out",
                    "unreachable",
                    "no route to host",
                    "connection reset",
                    "connection lost",
                    "closed",
                    "broken pipe",
                    "eof",
                ],
            ),
            (
                Problem::Missing,
                &[
                    "not found",
                    "cannot be found",
                    "no such file",
                    "not exist",
                    "find section",
                ],
            ),
        ];
        let error = error.to_lowercase();
        let mut found = SIGNS
            .iter()
            .filter(|(_, signs)| signs.iter().any(|it| error.contains(it)));
        match found.next() {
            _ if status == 404 => Self::Missing,
            Some((problem, _)) => *problem,
            None => Self::Other,
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::Missing => "This folder doesn't exist",
            Self::Forbidden => "You can't open this folder",
            Self::Taken => "Something else has this name",
            Self::Link => "It's a link to another folder",
            Self::Incomplete => "Not everything arrived",
            Self::Unreachable => "Can't reach the server",
            Self::Login => "Wrong name or password",
            Self::Key => "The server has another key than before",
            Self::Certificate => "The server's certificate isn't valid",
            Self::Rclone => "rclone doesn't run",
            Self::Cancelled | Self::Full | Self::Other => "It didn't work",
        }
    }
}

impl From<Problem> for io::Error {
    fn from(problem: Problem) -> Self {
        match problem {
            Problem::Cancelled => io::ErrorKind::Interrupted.into(),
            Problem::Missing => io::ErrorKind::NotFound.into(),
            Problem::Forbidden => io::ErrorKind::PermissionDenied.into(),
            Problem::Full => io::ErrorKind::StorageFull.into(),
            // At the end of a sentence.
            _ => {
                let (first, rest) = problem.text().split_at(1);
                io::Error::other(first.to_lowercase() + rest)
            }
        }
    }
}

/// Ends when nobody uses it anymore.
struct Rclone {
    process: Mutex<Child>,
    socket: PathBuf,
    ctx: Context,
}

impl Rclone {
    fn get(tools: &Tools, goes_on: &dyn Fn() -> bool) -> Result<Arc<Self>, Problem> {
        let mut running = lock(&RUNNING);
        if let Some(it) = running.upgrade().filter(|it| it.runs()) {
            return Ok(it);
        }
        let user = &tools.linux.user;
        let socket = format!("/run/user/{}/rclone", user.uid);
        // In a time zone that makes its dates easy to read. The program isn't told any password: all
        // could see that.
        let command = format!(
            "exec env TZ=UTC rclone rcd --config ~/{CONFIG} --ask-password=false \
            --rc-no-auth --rc-addr unix://{socket} \
            --ignore-times --contimeout 10s --timeout 30s --low-level-retries 2"
        );
        let host = PathBuf::from(format!("{}{socket}", arch_fs_root()));
        let _ = fs::remove_file(&host);
        let mut process = arch(&command, Some(user));
        process
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let rclone = Arc::new(Self {
            process: Mutex::new(process.spawn().map_err(|_| Problem::Rclone)?),
            socket: host,
            ctx: tools.ctx.clone(),
        });
        let start = Instant::now();
        while UnixStream::connect(&rclone.socket).is_err() {
            if !goes_on() {
                return Err(Problem::Cancelled);
            }
            if !rclone.runs() || start.elapsed() > START {
                return Err(Problem::Rclone);
            }
            thread::sleep(PAUSE / 2);
        }
        *running = Arc::downgrade(&rclone);
        Ok(rclone)
    }

    /// Android may have ended it.
    fn runs(&self) -> bool {
        matches!(lock(&self.process).try_wait(), Ok(None))
    }

    /// Returns the status and what it said. Hanging up stops whatever it was told to do.
    fn ask(
        &self,
        method: &str,
        params: &Value,
        goes_on: &dyn Fn() -> bool,
    ) -> io::Result<(u16, Value)> {
        let mut stream = UnixStream::connect(&self.socket)?;
        stream.set_read_timeout(Some(PAUSE))?;
        let params = params.to_string();
        let length = params.len();
        write!(
            stream,
            "POST /{method} HTTP/1.0\r\nContent-Type: application/json\r\n\
            Content-Length: {length}\r\n\r\n{params}"
        )?;
        let mut reply = Vec::new();
        let mut chunk = [0; 1 << 14];
        loop {
            match stream.read(&mut chunk).map_err(|it| (it.kind(), it)) {
                Ok(0) => break,
                Ok(length) => reply.extend_from_slice(&chunk[..length]),
                Err((io::ErrorKind::Interrupted, _)) => {}
                Err((io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut, _)) => {
                    if !goes_on() {
                        return Err(io::ErrorKind::Interrupted.into());
                    }
                }
                Err((_, error)) => return Err(error),
            }
        }
        let reply = String::from_utf8_lossy(&reply);
        let (head, body) = reply
            .split_once("\r\n\r\n")
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        let status = head.split(' ').nth(1).and_then(|it| it.parse().ok());
        Ok((status.unwrap_or(0), serde_json::from_str(body)?))
    }
}

impl Drop for Rclone {
    fn drop(&mut self) {
        let mut process = lock(&self.process);
        let _ = process.kill();
        let _ = process.wait();
        lock(&REACHED).clear();
        self.ctx.request_repaint();
    }
}

/// A file or folder, as rclone describes it.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Item {
    path: String,
    pub name: String,
    /// -1 if that isn't known.
    pub size: i64,
    pub mod_time: String,
    pub is_dir: bool,
}

/// What tells whether someone changed a file: its size and date.
pub type Stamp = (i64, String);

/// Talks to servers for as long as somebody wants that.
pub struct Network<'a> {
    pub tools: Tools,
    is_wanted: Box<dyn Fn() -> bool + 'a>,
    /// Go on until then in any case.
    tidies: Cell<Option<Instant>>,
    rclone: RefCell<Option<Arc<Rclone>>>,
}

impl<'a> Network<'a> {
    pub fn new(tools: &Tools, is_wanted: impl Fn() -> bool + 'a) -> Self {
        Self {
            tools: tools.clone(),
            is_wanted: Box::new(is_wanted),
            tidies: Cell::new(None),
            rclone: RefCell::new(None),
        }
    }

    pub fn goes_on(&self) -> bool {
        match self.tidies.get() {
            Some(until) => Instant::now() < until,
            None => (self.is_wanted)(),
        }
    }

    /// Keep the connections for a while.
    pub fn linger(self) {
        thread::sleep(LINGER);
    }

    /// Do this even if it was cancelled, but not for long.
    pub fn tidy<R>(&self, run: impl FnOnce() -> R) -> R {
        self.tidies.set(Some(Instant::now() + TIDY));
        let result = run();
        self.tidies.set(None);
        result
    }

    /// `path` is on the server that this is about.
    fn ask(&self, path: &Path, method: &str, params: Value) -> Result<Value, Problem> {
        self.ask_and(path, method, params, &|_| {})
    }

    /// `wait` runs every now and then until there is an answer.
    fn ask_and(
        &self,
        path: &Path,
        method: &str,
        params: Value,
        wait: &dyn Fn(&Rclone),
    ) -> Result<Value, Problem> {
        let mut held = self.rclone.borrow_mut();
        let rclone = match held.take().filter(|it| it.runs()) {
            Some(it) => it,
            None => Rclone::get(&self.tools, &|| self.goes_on())?,
        };
        let rclone = held.insert(rclone).clone();
        drop(held);
        let reply = rclone.ask(method, &params, &|| {
            wait(&rclone);
            self.goes_on()
        });
        let result = match reply {
            Ok((200, value)) => Ok(value),
            Ok((status, value)) => {
                let error = value["error"].as_str().unwrap_or_default();
                // It has names of servers and files in it. The other levels leave the device.
                log::trace!("rclone {method}: {error}");
                Err(Problem::read(status, error))
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => Err(Problem::Cancelled),
            Err(_) => Err(Problem::Rclone),
        };
        if let Some(name) = server(path) {
            let mut reached = lock(&REACHED);
            match result {
                Ok(_) if !reached.iter().any(|it| it == name) => reached.push(name.into()),
                Err(Problem::Unreachable | Problem::Login) => reached.retain(|it| it != name),
                _ => {}
            }
        }
        result
    }

    /// How rclone calls it: where to start, and the path from there. Files in Linux are paths of
    /// Android here, too.
    fn place(&self, path: &Path) -> Result<(String, String), Problem> {
        let linux = &self.tools.linux;
        let text = |path: &Path| path.to_str().map(String::from).ok_or(Problem::Missing);
        let Some(name) = server(path) else {
            let folder = path.parent().ok_or(Problem::Missing)?;
            let name = path.file_name().unwrap_or_default();
            // Android can refuse to set a date there, and then rclone gives up on the file.
            let start = match is_android(path) {
                true => ":local,no_set_modtime=true:",
                false => "",
            };
            let folder = text(&linux.seen(folder))?;
            return Ok((format!("{start}{folder}"), text(Path::new(name))?));
        };
        let rest = path.strip_prefix(top(name)).unwrap_or(path);
        let mut parts = rest.components();
        if !parts.all(|it| matches!(it, Component::Normal(_))) {
            return Err(Problem::Missing);
        }
        let mut servers = servers(linux).into_iter();
        let (_, address) = servers.find(|(it, _)| it == name).ok_or(Problem::Missing)?;
        let folder = Address::read(&address).map_or(String::new(), |it| it.folder);
        Ok((format!("{name}:{folder}"), text(rest)?))
    }

    /// The same in one piece.
    fn whole(&self, path: &Path) -> Result<String, Problem> {
        let (start, rest) = self.place(path)?;
        let gap = rest.is_empty() || start.ends_with(['/', ':']);
        Ok(format!("{start}{}{rest}", if gap { "" } else { "/" }))
    }

    /// What is in a folder, or also what is in those in there.
    pub fn list(&self, folder: &Path, deep: bool) -> Result<Vec<Item>, Problem> {
        let (start, rest) = self.place(folder)?;
        let options = json!({ "recurse": deep, "noMimeType": true });
        let params = json!({ "fs": start, "remote": rest, "opt": options });
        let mut reply = self.ask(folder, "operations/list", params)?;
        serde_json::from_value(reply["list"].take()).map_err(|_| Problem::Other)
    }

    /// Nothing if it isn't there.
    pub fn stat(&self, path: &Path) -> Result<Option<Item>, Problem> {
        let (start, rest) = self.place(path)?;
        let params = json!({ "fs": start, "remote": rest });
        let mut reply = self.ask(path, "operations/stat", params)?;
        serde_json::from_value(reply["item"].take()).map_err(|_| Problem::Other)
    }

    pub fn stamp(&self, file: &Path) -> Result<Option<Stamp>, Problem> {
        Ok(self.stat(file)?.map(|it| (it.size, it.mod_time)))
    }

    /// How large everything in a folder is, and how many files that are.
    pub fn size(&self, folder: &Path) -> Result<(u64, u64), Problem> {
        let params = json!({ "fs": self.whole(folder)? });
        let reply = self.ask(folder, "operations/size", params)?;
        let number = |key: &str| reply[key].as_u64().unwrap_or(0);
        Ok((number("bytes"), number("count")))
    }

    /// The same for files and folders, most of which are in the same place.
    pub fn weigh(&self, files: &[PathBuf]) -> Result<(u64, u64), Problem> {
        let (mut size, mut count) = (0, 0);
        for files in files.chunk_by(|one, next| one.parent() == next.parent()) {
            let folder = files[0].parent().unwrap_or(&files[0]);
            let names: HashSet<_> = files.iter().map(|it| name(it)).collect();
            let items = self.list(folder, false)?.into_iter();
            for item in items.filter(|it| names.contains(&it.name)) {
                let (more, files) = match item.is_dir {
                    true => self.size(&folder.join(&item.name))?,
                    false => (item.size.max(0) as u64, 1),
                };
                size += more;
                count += files;
            }
        }
        Ok((size, count))
    }

    /// What tells whether anything in there changed.
    pub fn print(&self, path: &Path) -> Result<u64, Problem> {
        let item = self.stat(path)?.ok_or(Problem::Missing)?;
        let inner = match item.is_dir {
            true => self.list(path, true)?,
            false => Vec::new(),
        };
        // They can come in any order.
        let prints = inner.iter().chain([&item]).map(|it| {
            let mut hasher = DefaultHasher::new();
            let about = (!it.is_dir).then_some((it.size, &it.mod_time));
            (&it.path, about).hash(&mut hasher);
            hasher.finish()
        });
        Ok(prints.fold(0, u64::wrapping_add))
    }

    pub fn create_folder(&self, path: &Path) -> Result<(), Problem> {
        let (start, rest) = self.place(path)?;
        let params = json!({ "fs": start, "remote": rest });
        self.ask(path, "operations/mkdir", params).map(drop)
    }

    /// For good.
    pub fn remove(&self, path: &Path) -> Result<(), Problem> {
        let (start, rest) = self.place(path)?;
        if rest.is_empty() {
            return Err(Problem::Forbidden);
        }
        let item = self.stat(path)?.ok_or(Problem::Missing)?;
        if !item.is_dir {
            let params = json!({ "fs": start, "remote": rest });
            return self.ask(path, "operations/deletefile", params).map(drop);
        }
        // rclone follows links, also to folders that nobody wanted to delete.
        let start = start.replacen(':', ",skip_links=true:", 1);
        let params = json!({ "fs": start, "remote": rest });
        if self.ask(path, "operations/stat", params.clone())?["item"].is_null() {
            return Err(Problem::Link);
        }
        self.ask(path, "operations/purge", params).map(drop)
    }

    /// On the same server. Nothing may have the new name: rclone would delete that first.
    fn shift(&self, from: &Path, to: &Path, is_folder: bool) -> Result<(), Problem> {
        if is_folder {
            let params = json!({
                "srcFs": self.whole(from)?,
                "dstFs": self.whole(to)?,
                "createEmptySrcDirs": true,
                "deleteEmptySrcDirs": true,
            });
            return self.ask(to, "sync/move", params).map(drop);
        }
        let ((start, file), (end, name)) = (self.place(from)?, self.place(to)?);
        let params = json!({
            "srcFs": start, "srcRemote": file, "dstFs": end, "dstRemote": name,
        });
        self.ask(to, "operations/movefile", params).map(drop)
    }

    /// On the same server, and only if nothing has the new name.
    pub fn rename(&self, from: &Path, to: &Path) -> Result<(), Problem> {
        let is_folder = self.stat(from)?.ok_or(Problem::Missing)?.is_dir;
        if self.stat(to)?.is_none() {
            return self.shift(from, to, is_folder);
        }
        let in_small = |it: &Path| it.to_string_lossy().to_lowercase();
        if in_small(from) != in_small(to) {
            return Err(Problem::Taken);
        }
        // For a server that ignores case, this is the file itself.
        let aside = part(from);
        let moved = self.shift(from, &aside, is_folder);
        let result = moved.and_then(|_| match self.stat(to)? {
            None => self.shift(&aside, to, is_folder),
            Some(_) => Err(Problem::Taken),
        });
        if result.is_err() {
            self.put_back(&aside, from);
        }
        result
    }

    /// Also if something has the new name. That stays until it worked.
    pub fn replace(&self, from: &Path, to: &Path) -> Result<(), Problem> {
        let Some(old) = self.stat(to)? else {
            return self.rename(from, to);
        };
        let aside = part(to);
        let moved = self.shift(to, &aside, old.is_dir);
        let result = moved.and_then(|_| self.rename(from, to));
        match result {
            Ok(()) => self.sweep(aside),
            Err(_) => self.put_back(&aside, to),
        }
        result
    }

    /// Even if it seems that the file never got there: perhaps only the answer was lost.
    fn put_back(&self, aside: &Path, to: &Path) {
        let _ = self.tidy(|| self.rename(aside, to));
    }

    /// This path, or one with a number if the name is taken.
    pub fn free(&self, path: &Path) -> Result<PathBuf, Problem> {
        for path in numbered(path) {
            if self.stat(&path)?.is_none() {
                return Ok(path);
            }
        }
        Err(Problem::Taken)
    }

    /// To, from or between servers. `progress` gets what is done, as `jobs::weigh` counts it.
    pub fn copy(
        &self,
        source: &Path,
        target: &Path,
        is_folder: bool,
        progress: &dyn Fn(u64),
    ) -> Result<(), Problem> {
        match server(target) {
            None => self.pour(source, target, is_folder, progress),
            Some(_) => self.in_one_go(target, |part| {
                self.pour(source, part, is_folder, progress)?;
                self.rename(part, target)
            }),
        }
    }

    /// Bring back a file that was `known` like this. If it isn't like that anymore, both stay.
    /// Returns where it is now.
    pub fn bring_back(
        &self,
        source: &Path,
        target: &Path,
        known: &Option<Stamp>,
    ) -> Result<(PathBuf, Option<Stamp>), Problem> {
        self.in_one_go(target, |part| {
            self.pour(source, part, false, &|_| {})?;
            let now = self.stamp(target)?;
            let place = match now.is_none() || now == *known {
                true => target.to_owned(),
                false => self.free(target)?,
            };
            self.replace(part, &place)?;
            let stamp = self.stamp(&place)?;
            Ok((place, stamp))
        })
    }

    /// Give `run` another name on the server, so that a cut file never has the right one, even if
    /// the server is gone by then.
    fn in_one_go<R>(
        &self,
        target: &Path,
        run: impl FnOnce(&Path) -> Result<R, Problem>,
    ) -> Result<R, Problem> {
        let part = part(target);
        let result = run(&part);
        if result.is_err() {
            self.sweep(part);
        }
        result
    }

    /// Delete it without making anybody wait, also if this was cancelled.
    fn sweep(&self, path: PathBuf) {
        let (tools, rclone) = (self.tools.clone(), self.rclone.borrow().clone());
        thread::spawn(move || {
            let network = Network::new(&tools, || true);
            network.rclone.replace(rclone);
            network.remove(&path)
        });
    }

    fn pour(
        &self,
        source: &Path,
        target: &Path,
        is_folder: bool,
        progress: &dyn Fn(u64),
    ) -> Result<(), Problem> {
        let group = unique();
        let look = |rclone: &Rclone| {
            let params = json!({ "group": group, "short": true });
            if let Ok((200, it)) = rclone.ask("core/stats", &params, &|| true) {
                let number = |key: &str| it[key].as_u64().unwrap_or(0);
                progress(number("bytes") + number("transfers") * FILE);
            }
        };
        let far = server(target).map_or(source, |_| target);
        let mut params = json!({ "_group": group });
        let method = if is_folder {
            // An empty one would be left out.
            self.create_folder(target)?;
            params["srcFs"] = self.whole(source)?.into();
            params["dstFs"] = self.whole(target)?.into();
            params["createEmptySrcDirs"] = true.into();
            "sync/copy"
        } else {
            let ((start, file), (end, name)) = (self.place(source)?, self.place(target)?);
            params["srcFs"] = start.into();
            params["srcRemote"] = file.into();
            params["dstFs"] = end.into();
            params["dstRemote"] = name.into();
            "operations/copyfile"
        };
        let result = self.ask_and(far, method, params, &look);
        if let Some(rclone) = &*self.rclone.borrow() {
            look(rclone);
        }
        if result == Err(Problem::Cancelled) {
            // It still writes for a moment, and what is there gets deleted next.
            thread::sleep(PAUSE * 3);
        }
        result?;
        // It leaves out what it can't read, and a move would then delete that.
        match is_folder && self.size(source)?.1 != self.size(target)?.1 {
            true => Err(Problem::Incomplete),
            false => Ok(()),
        }
    }

    /// Add a server, or change what is known about it. Passwords only leave through the socket, and
    /// rclone keeps them where only the user can read them.
    pub fn keep(&self, name: &str, is_new: bool, params: Value) -> Result<(), Problem> {
        let method = if is_new {
            "config/create"
        } else {
            "config/update"
        };
        let options = json!({ "obscure": true, "nonInteractive": true });
        let params = json!({
            "name": name, "type": params["type"], "parameters": params, "opt": options,
        });
        self.ask(Path::new(""), method, params).map(drop)
    }

    /// See what a server says. rclone remembers its key at the first time.
    pub fn greet(&self, name: &str, folder: &str) -> Result<(), Problem> {
        let start = format!("{name},pin_host_key=true:{folder}");
        let params = json!({ "fs": start, "remote": "" });
        self.ask(&top(name), "operations/list", params).map(drop)
    }

    pub fn forget(&self, name: &str) -> Result<(), Problem> {
        let params = json!({ "name": name });
        self.ask(Path::new(""), "config/delete", params).map(drop)
    }
}

/// Next to a file, for what isn't complete.
fn part(target: &Path) -> PathBuf {
    let name = name(target);
    let start = &name[..name.floor_char_boundary(200)];
    target.with_file_name(format!(".{start}.{}.part", unique()))
}

pub fn forget(tools: &Tools, name: &str) {
    let (tools, name) = (tools.clone(), name.to_owned());
    thread::spawn(move || {
        let _ = Network::new(&tools, || true).forget(&name);
        tools.ctx.request_repaint();
    });
}
