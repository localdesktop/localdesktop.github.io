//! Connects a terminal to a shell of the user.

use std::{
    fs,
    io::{pipe, PipeReader, PipeWriter, Write},
    os::fd::OwnedFd,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::Instant,
};

use alacritty_terminal::{
    event::{Event, EventListener},
    sync::FairMutex,
    term::{test::TermSize, Config},
    vte::ansi::{Processor, StdSyncHandler},
    Term,
};
use egui::Context;
use rustix::{
    event::{poll, PollFd, PollFlags},
    fs::{fcntl_setfl, OFlags},
    io::{read, write, Errno},
    pty::{grantpt, openpt, ptsname, unlockpt, OpenptFlags},
    termios::{tcgetpgrp, tcsetwinsize, Winsize},
};

use super::colors;
use crate::{
    android::desktop::session::{self, quote},
    core::config::arch_fs_root,
};

/// They are only worth a name when they run a script.
const SHELLS: [&str; 6] = ["bash", "dash", "fish", "nu", "sh", "zsh"];

/// What happened since the terminal was last drawn.
#[derive(Default)]
pub struct News {
    pub title: Option<String>,
    pub bell: bool,
    /// For the clipboard.
    pub copied: Option<String>,
    pub end: Option<End>,
    /// Answers to what the shell asked.
    replies: Vec<u8>,
    /// Nobody has looked yet, so there is no need to ask for that again.
    unseen: bool,
    /// The terminal device of the shell, such as `/dev/pts/3`.
    device: String,
}

#[derive(Clone, Copy, PartialEq)]
pub enum End {
    /// Keep the window, to show why.
    Failed,
    Done,
}

#[derive(Clone, Default)]
pub struct Listener(Arc<Mutex<News>>);

impl Listener {
    fn news(&self) -> MutexGuard<'_, News> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let mut news = self.news();
        // Seen from other tabs too.
        news.unseen &= !matches!(
            event,
            Event::Title(_) | Event::Bell | Event::ClipboardStore(..)
        );
        match event {
            Event::Title(title) => match title.strip_prefix(&ending(&news.device)) {
                Some(code) => {
                    news.end = Some(match code {
                        "0" => End::Done,
                        _ => End::Failed,
                    })
                }
                None => news.title = Some(title),
            },
            Event::ResetTitle => news.title = None,
            Event::Bell => news.bell = true,
            Event::ClipboardStore(_, text) => news.copied = Some(text),
            Event::PtyWrite(text) => news.replies.extend(text.bytes()),
            Event::ColorRequest(index, format) => {
                news.replies.extend(format(colors::default(index)).bytes());
            }
            _ => {}
        }
    }
}

/// What a terminal is called once its shell has ended, followed by the exit code. The shell can't
/// just close the device: programs it left in the background keep that open.
fn ending(device: &str) -> String {
    format!("{device} ended with ")
}

pub struct Pty {
    pub term: Arc<FairMutex<Term<Listener>>>,
    listener: Listener,
    pub master: Arc<OwnedFd>,
    input: PipeWriter,
}

impl Pty {
    /// Run a command, or the user's shell, in a `folder` like that of `Self::folder`, or at home. It
    /// is a child of the session's shell, like all apps: D-Bus and X11 refuse those from another
    /// PRoot.
    pub fn start(
        ctx: &Context,
        command: Option<&str>,
        folder: Option<PathBuf>,
        size: TermSize,
    ) -> std::io::Result<Self> {
        let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
        let master = openpt(flags)?;
        grantpt(&master)?;
        unlockpt(&master)?;
        fcntl_setfl(&master, OFlags::RDWR | OFlags::NONBLOCK)?;
        let device = ptsname(&master, Vec::new())?.to_string_lossy().into_owned();
        let (commands, input) = pipe()?;
        let listener = Listener::default();
        listener.news().device = device.clone();
        let term = Term::new(Config::default(), &size, listener.clone());
        let pty = Self {
            term: Arc::new(FairMutex::new(term)),
            listener: listener.clone(),
            master: Arc::new(master),
            input,
        };
        pty.resize(&size);

        let (term, master, ctx) = (pty.term.clone(), pty.master.clone(), ctx.clone());
        thread::spawn(move || {
            if let Err(error) = run(&term, &listener, &master, &commands, &ctx) {
                log::warn!("Lost a terminal: {error}");
            }
        });
        // An interactive shell ends with the code of whatever ran last in it.
        let (command, code) = match command {
            Some(command) => (command, "$?"),
            None => ("exec \"$SHELL\"", "0"),
        };
        // Ctrl+C does nothing in what a shell runs in the background, unless told otherwise.
        session::run(&format!(
            "{{
            cd
            {}
            export COLORTERM=truecolor SHELL=\"$(getent passwd \"$USER\" | cut -d: -f7)\"
            setsid -cw env --default-signal sh -c {}
            printf '\\030\\033]2;{}%d\\a' {code}
            }} <>{device} >&0 2>&1",
            folder.map_or(String::new(), |it| format!("cd {} 2>/dev/null", quote(it))),
            quote(command),
            ending(&device),
        ));
        Ok(pty)
    }

    pub fn resize(&self, size: &TermSize) {
        let size = Winsize {
            ws_row: size.screen_lines as u16,
            ws_col: size.columns as u16,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        if let Err(error) = tcsetwinsize(&*self.master, size) {
            log::warn!("Failed to resize a terminal: {error}");
        }
    }

    pub fn send(&mut self, input: &[u8]) {
        // It fails once the shell has ended.
        let _ = self.input.write_all(input);
    }

    /// What is new, for a terminal that is on the screen.
    pub fn see_news(&self) -> MutexGuard<'_, News> {
        let mut news = self.listener.news();
        news.unseen = false;
        news
    }

    pub fn title(&self) -> Option<String> {
        self.listener.news().title.clone()
    }

    pub fn end(&self) -> Option<End> {
        self.listener.news().end
    }

    /// The numbers and names of the processes in front: the shell, or what it runs.
    fn processes(&self) -> Vec<(String, String)> {
        let Ok(group) = tcgetpgrp(&*self.master) else {
            return Vec::new();
        };
        let group = group.as_raw_nonzero().to_string();
        let all = fs::read_dir("/proc").into_iter().flatten().flatten();
        let stats = all.filter_map(|it| fs::read_to_string(it.path().join("stat")).ok());
        let processes = stats.filter_map(|stat| {
            // It starts like `12 (vim) S 1 12`, with the group last.
            let (start, rest) = stat.rsplit_once(") ")?;
            let (id, name) = start.split_once(" (")?;
            (rest.split(' ').nth(2)? == group).then(|| (id.into(), name.into()))
        });
        processes.collect()
    }

    /// The name of the program that runs in it, unless that is a shell that waits for a command.
    pub fn program(&self) -> Option<String> {
        let processes = self.processes();
        let is_shell = |name: &String| SHELLS.contains(&name.as_str());
        let (id, name) = processes.first()?;
        let line = fs::read_to_string(format!("/proc/{id}/cmdline")).unwrap_or_default();
        let mut options = line.split('\0').skip(1);
        if is_shell(name) && options.all(|it| it.is_empty() || it.starts_with('-')) {
            return None;
        }
        let other = processes.iter().find(|(_, name)| !is_shell(name));
        Some(other.map_or(name, |(_, name)| name).clone())
    }

    pub fn folder(&self) -> Option<PathBuf> {
        let (id, _) = self.processes().into_iter().next()?;
        let folder = fs::read_link(format!("/proc/{id}/cwd")).ok()?;
        let inner = folder.strip_prefix(arch_fs_root());
        Some(inner.map_or(folder.clone(), |it| Path::new("/").join(it)))
    }
}

/// Pass on what the shell prints and what the user types, until either is gone. Then the device
/// closes, which hangs up on everything that still runs in it.
fn run(
    term: &FairMutex<Term<Listener>>,
    listener: &Listener,
    master: &OwnedFd,
    commands: &PipeReader,
    ctx: &Context,
) -> rustix::io::Result<()> {
    let mut parser = Processor::<StdSyncHandler>::new();
    let mut buffer = vec![0; 1 << 16];
    let mut input = Vec::new();
    loop {
        let interest = match input.is_empty() {
            true => PollFlags::IN,
            false => PollFlags::IN | PollFlags::OUT,
        };
        let mut fds = [
            PollFd::new(commands, PollFlags::IN),
            PollFd::new(master, interest),
        ];
        // An app that draws a frame in one go may never say that it is complete.
        let timeout = parser.sync_timeout().sync_timeout().map_or(-1, |at| {
            at.saturating_duration_since(Instant::now()).as_millis() as i32 + 1
        });
        match poll(&mut fds, timeout) {
            Err(Errno::INTR) => continue,
            result => result?,
        };
        let [typed, printed] = [fds[0].revents(), fds[1].revents()];

        if !typed.is_empty() {
            match read(commands, &mut buffer)? {
                0 => return Ok(()),
                length => input.extend(&buffer[..length]),
            }
        }
        if printed.contains(PollFlags::OUT) {
            let written = write(master, &input)?;
            input.drain(..written);
        }
        let mut length = 0;
        let mut lost = false;
        if printed.intersects(PollFlags::IN | PollFlags::HUP) {
            while length < buffer.len() {
                match read(master, &mut buffer[length..]) {
                    Ok(0) | Err(Errno::IO) => lost = true,
                    Ok(more) => {
                        length += more;
                        continue;
                    }
                    Err(Errno::AGAIN | Errno::INTR) => {}
                    Err(error) => return Err(error),
                }
                break;
            }
        }

        let mut term = term.lock();
        if length > 0 {
            parser.advance(&mut *term, &buffer[..length]);
        } else if typed.is_empty() && printed.is_empty() {
            parser.stop_sync(&mut *term);
        }
        let mut news = listener.news();
        if lost && news.end.is_none() {
            news.end = Some(End::Failed);
        }
        let failed = news.end == Some(End::Failed);
        input.append(&mut news.replies);
        let seen = !std::mem::replace(&mut news.unseen, true);
        let ended = news.end.is_some();
        drop(news);
        if failed {
            parser.advance(
                &mut *term,
                b"\x1b[?25l\x1b[m\r\n\x1b[90mProcess exited\x1b[m",
            );
        }
        drop(term);
        if seen || ended {
            ctx.request_repaint();
        }
        if ended {
            return Ok(());
        }
    }
}
