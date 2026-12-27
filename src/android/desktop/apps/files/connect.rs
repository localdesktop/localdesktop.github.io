//! Adding a server: what its address means, and the dialog that asks for it.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::mpsc::{channel, Receiver, Sender},
    thread,
    time::Duration,
};

use egui::{vec2, Align2, Margin, Spinner, TextEdit, Ui};
use serde_json::{json, Value};

use super::{
    dialogs::{buttons, heading},
    folder::Tools,
    network::{self, is_open, Network, Problem, ADDRESS},
};
use crate::android::{
    desktop::{dbus, session::quote, shell::widgets::primary_button},
    proot::{
        apps::{self, Job},
        process::arch,
    },
};

const PACKAGES: &str = "rclone openssh";
/// For what others install, and for ssh.
const PAUSE: Duration = Duration::from_millis(100);
/// With the user's own settings and keys, without questions that nobody would see, and not waiting
/// forever for a server that is gone.
const SSH: &str = "ssh -o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=10";

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Smb,
    Ssh,
    Web,
}

pub struct Address {
    kind: Kind,
    user: String,
    host: String,
    port: Option<u16>,
    /// Where to start on the server, unless its address says that.
    pub folder: String,
    /// All of it, but without a password.
    text: String,
}

impl Address {
    pub fn read(text: &str) -> Option<Self> {
        let text = text.trim();
        let slashes = text.replace('\\', "/");
        let (kind, rest) = if let Some(rest) = slashes.strip_prefix("//") {
            (Kind::Smb, rest)
        } else if let Some((scheme, rest)) = text.split_once("://") {
            let kind = match &*scheme.to_lowercase() {
                "smb" => Kind::Smb,
                "sftp" | "ssh" => Kind::Ssh,
                "https" | "http" => Kind::Web,
                _ => return None,
            };
            (kind, rest)
        } else {
            (Kind::Ssh, text.strip_prefix("ssh ").unwrap_or(text).trim())
        };
        let (server, folder) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let (login, host) = server.rsplit_once('@').unwrap_or(("", server));
        let user = login.split(':').next().unwrap_or_default();
        let (host, port) = match host.rsplit_once(':') {
            Some((host, port)) if !host.contains(':') || host.ends_with(']') => {
                (host, Some(port.parse().ok()?))
            }
            _ => (host, None),
        };
        // Neither may turn into an option of ssh, and the file of rclone has a line for each. With a
        // ` it would put quotes around that.
        let fits = |text: &str, more: &str| {
            !text.starts_with('-')
                && text
                    .chars()
                    .all(|it| it.is_alphanumeric() || more.contains(it))
        };
        let is_possible = !host.is_empty()
            && fits(host, "._-:[]%")
            && fits(user, "._-+$\\;@")
            && !folder.contains(|it: char| it.is_control() || it == '`');
        if !is_possible {
            return None;
        }
        let folder = match folder.contains('%') && text.contains("://") {
            true => dbus::path(&format!("file://{folder}"))?.to_str()?.into(),
            false => folder.to_string(),
        };
        let text = text.replacen(&format!("{login}@"), &format!("{user}@"), 1);
        Some(Self {
            kind,
            user: user.into(),
            host: host.trim_matches(['[', ']']).into(),
            port,
            folder: match kind {
                Kind::Smb => folder.trim_matches('/').into(),
                Kind::Ssh => folder,
                // It is in the address that rclone gets.
                Kind::Web => String::new(),
            },
            text,
        })
    }

    /// In the sidebar. rclone doesn't take every name.
    fn name(&self) -> String {
        let share = self.folder.rsplit('/').next().unwrap_or_default();
        let name = match self.kind {
            Kind::Smb if !share.is_empty() => share,
            _ => &self.host,
        };
        let fits = |it: char| it.is_alphanumeric() || "_.+@- ".contains(it);
        let name = name.replace(|it| !fits(it), "_");
        let name = name.trim_start_matches(['-', ' ']).trim_end();
        if name.is_empty() { "Server" } else { name }.into()
    }

    /// What rclone has to know, with a name and a password if the server wants them.
    fn params(&self, login: Option<&(String, String)>) -> Value {
        let mut params = match self.kind {
            Kind::Smb => json!({ "type": "smb", "host": self.host }),
            Kind::Ssh => json!({ "type": "sftp", "host": self.host, "shell_type": "none" }),
            Kind::Web => {
                let url = match &*self.user {
                    "" => self.text.clone(),
                    user => self.text.replacen(&format!("{user}@"), "", 1),
                };
                json!({ "type": "webdav", "url": url, "vendor": "other" })
            }
        };
        params[ADDRESS] = self.text.clone().into();
        if let Some(port) = self.port {
            params["port"] = port.to_string().into();
        }
        let user = login.map_or(&self.user, |(user, _)| user);
        let (domain, user) = match self.kind {
            Kind::Smb => user.split_once(['\\', ';']).unwrap_or(("", user)),
            _ => ("", &**user),
        };
        for (key, value) in [("domain", domain), ("user", user)] {
            if !value.is_empty() {
                params[key] = value.into();
            }
        }
        if let Some((_, password)) = login {
            params["pass"] = password.clone().into();
        }
        params
    }

    /// For ssh, which reads the rest in the user's settings. No `--` in front: after that, it would
    /// take the `-s sftp` that rclone adds for a command.
    fn target(&self) -> String {
        let port = self.port.map_or(String::new(), |it| format!("-p {it} "));
        let user = match &*self.user {
            "" => String::new(),
            it => format!("{it}@"),
        };
        port + &quote(user + &self.host)
    }
}

/// Returns the folder that then opens.
fn connect(
    network: &Network,
    address: &Address,
    login: Option<&(String, String)>,
    say: &dyn Fn(&'static str),
) -> Result<PathBuf, Problem> {
    install(network, say)?;
    say("Connecting");
    let servers = network::servers(&network.tools.linux);
    let known = servers.iter().find(|(_, it)| *it == address.text);
    if let (Some((name, _)), None) = (known, login) {
        let top = network::top(name);
        match network.list(&top, false) {
            // All that rclone says if ssh can't log in. Below, ssh tells why.
            Err(Problem::Unreachable) if address.kind == Kind::Ssh => {}
            result => return result.map(|_| top),
        }
    }
    let name = known.map_or_else(
        || {
            let is_free = |name: &String| !servers.iter().any(|(it, _)| it == name);
            let name = address.name();
            let more = (2..).map(|it| format!("{name} {it}"));
            let mut names = std::iter::once(name.clone()).chain(more);
            names.find(is_free).unwrap_or_default()
        },
        |(name, _)| name.clone(),
    );
    let mut params = address.params(login);
    let by_password = address.kind == Kind::Ssh && login.is_some();
    if by_password {
        // rclone's own ssh takes passwords, but doesn't read the user's settings.
        let settings = ssh(network, &format!("ssh -G {}", address.target()))?;
        for line in settings.lines() {
            match line.split_once(' ') {
                Some(("hostname", host)) => params["host"] = host.into(),
                Some(("port", port)) => params["port"] = port.into(),
                Some(("user", user)) if params["user"].is_null() => params["user"] = user.into(),
                _ => {}
            }
        }
        params["ssh"] = "".into();
    } else if address.kind == Kind::Ssh {
        let target = address.target();
        // This one tells what is wrong. It also remembers the key of a server it doesn't know.
        let first = "-o StrictHostKeyChecking=accept-new -s";
        match ssh(network, &format!("{SSH} {first} {target} sftp")) {
            // Not every server ends this well.
            Ok(_) | Err(Problem::Other) => {}
            Err(problem) => return Err(problem),
        }
        params["ssh"] = format!("{SSH} {}", target.replace('\'', "")).into();
    }
    let top = network::top(&name);
    let result = network
        .keep(&name, known.is_none(), params)
        .and_then(|_| match by_password {
            true => network.greet(&name, &address.folder),
            false => network.list(&top, false).map(drop),
        });
    if result.is_err() && known.is_none() {
        let _ = network.tidy(|| network.forget(&name));
    }
    result.map(|_| top)
}

fn install(network: &Network, say: &dyn Fn(&'static str)) -> Result<(), Problem> {
    let job = Job::Install(PACKAGES.into());
    let is_there = || {
        let programs = ["/usr/bin/rclone", "/usr/bin/ssh"].map(Path::new);
        let linux = &network.tools.linux;
        !apps::is_left(&job) && programs.iter().all(|it| linux.content(it).exists())
    };
    if is_there() {
        return Ok(());
    }
    say("Installing rclone");
    apps::add(job.clone());
    while apps::is_left(&job) {
        if !network.goes_on() {
            apps::stop(&job);
            return Err(Problem::Cancelled);
        }
        thread::sleep(PAUSE);
    }
    is_there().then_some(()).ok_or(Problem::Rclone)
}

/// Returns what it prints.
fn ssh(network: &Network, command: &str) -> Result<String, Problem> {
    let mut process = arch(&format!("exec {command}"), Some(&network.tools.linux.user));
    process
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = process.spawn().map_err(|_| Problem::Other)?;
    while matches!(child.try_wait(), Ok(None)) {
        if !network.goes_on() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Problem::Cancelled);
        }
        thread::sleep(PAUSE);
    }
    let output = child.wait_with_output().map_err(|_| Problem::Other)?;
    match output.status.success() {
        true => Ok(String::from_utf8_lossy(&output.stdout).into_owned()),
        false => Err(Problem::read(0, &String::from_utf8_lossy(&output.stderr))),
    }
}

enum News {
    Status(&'static str),
    Done(Result<PathBuf, Problem>),
}

#[derive(Default)]
pub struct Connect {
    address: String,
    user: String,
    password: String,
    /// The server wants a name and a password.
    asks: bool,
    /// What it does, or why that didn't work.
    status: &'static str,
    /// Dropping it cancels what goes on.
    work: Option<(Receiver<News>, Sender<()>)>,
    /// The first empty field has the focus.
    focused: bool,
}

impl Connect {
    /// To a server that doesn't take the password anymore.
    pub fn again(address: String) -> Self {
        let mut dialog = Self {
            address,
            ..Self::default()
        };
        dialog.ask(Problem::Login.text());
        dialog
    }

    fn ask(&mut self, status: &'static str) {
        if let (false, Some(address)) = (self.asks, Address::read(&self.address)) {
            self.user = address.user;
        }
        self.password.clear();
        self.asks = true;
        self.focused = false;
        self.status = status;
    }

    pub fn height(&self) -> f32 {
        if self.asks {
            280.0
        } else {
            192.0
        }
    }

    fn start(&mut self, tools: &Tools) {
        let Some(address) = Address::read(&self.address) else {
            self.status = "This address isn't possible";
            return;
        };
        let login = (self.user.trim().to_string(), self.password.clone());
        if login.0.contains(char::is_control) || login.1.contains(char::is_control) {
            self.status = Problem::Login.text();
            return;
        }
        let login = self.asks.then_some(login);
        let ((sender, news), (open, closed)) = (channel(), channel());
        let tools = tools.clone();
        thread::spawn(move || {
            let send = |news| {
                let _ = sender.send(news);
                tools.ctx.request_repaint();
            };
            let network = Network::new(&tools, || is_open(&closed));
            let say = |status| send(News::Status(status));
            let result = connect(&network, &address, login.as_ref(), &say);
            send(News::Done(result));
            network.linger();
        });
        self.work = Some((news, open));
        self.status = "Connecting";
    }

    /// Returns something once it is done: the folder to show, if there is one.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        tools: &Tools,
        enter: bool,
        escape: bool,
    ) -> Option<Option<PathBuf>> {
        let news = self.work.iter().flat_map(|(news, _)| news.try_iter());
        for news in news.collect::<Vec<_>>() {
            match news {
                News::Status(status) => self.status = status,
                News::Done(Ok(folder)) => return Some(Some(folder)),
                News::Done(Err(problem)) => {
                    self.work = None;
                    match problem {
                        // A share for guests refuses to list anything to those without a name.
                        Problem::Login | Problem::Forbidden if !self.asks => self.ask(""),
                        // Some servers answer them with nonsense.
                        Problem::Other if !self.asks => self.ask(problem.text()),
                        Problem::Login => self.ask(problem.text()),
                        _ => self.status = problem.text(),
                    }
                }
            }
        }
        heading(ui, "Connect to server");
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 8.0;
        let is_idle = self.work.is_none();
        let mut wants_focus = !std::mem::replace(&mut self.focused, true);
        ui.add_enabled_ui(is_idle, |ui| {
            let mut field = |text: &mut String, hint: &str, is_secret: bool| {
                let is_empty = text.is_empty();
                let field = TextEdit::singleline(text)
                    .hint_text(hint)
                    .password(is_secret)
                    .align(Align2::LEFT_CENTER)
                    .margin(Margin::symmetric(8, 6));
                let field = ui.add_sized(vec2(ui.available_width(), 36.0), field);
                if is_empty && std::mem::take(&mut wants_focus) {
                    field.request_focus();
                }
            };
            field(&mut self.address, "smb://server/share", false);
            if self.asks {
                field(&mut self.user, "Name", false);
                field(&mut self.password, "Password", true);
            }
        });
        ui.horizontal(|ui| {
            if is_idle {
                ui.colored_label(ui.visuals().error_fg_color, self.status);
            } else {
                ui.add(Spinner::new().size(16.0));
                ui.label(self.status);
            }
        });
        let clicked = buttons(ui, |ui| {
            let connect = ui.add_enabled_ui(is_idle, |ui| primary_button(ui, "Connect"));
            let cancel = ui.button("Cancel").clicked();
            (connect.inner.clicked() || cancel).then_some(cancel)
        });
        if escape || clicked == Some(true) {
            return Some(None);
        }
        if is_idle && (enter || clicked.is_some()) {
            self.start(tools);
        }
        None
    }
}
