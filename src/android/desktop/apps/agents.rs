//! The page about agents in Settings: which programs have our tools, see `localdesktop-mcp`.

use std::{
    fs, io,
    process::{ExitStatus, Stdio},
    sync::mpsc::Receiver,
};

use egui::{Button, Ui};
use serde_json::{json, Map, Value};

use super::{
    files::Linux,
    settings::{on_thread, receive, value},
};
use crate::android::{
    desktop::{
        settings::replace,
        shell::{widgets, Shared},
    },
    proot::process::arch,
};

/// Our server, and what it is called in the settings of agents.
const COMMAND: &str = "localdesktop-mcp";
const NAME: &str = "desktop";

const UNREADABLE: &str = "Its settings file can't be changed";
const TAKEN: &str = "It has another tool named desktop";

struct Program {
    name: &'static str,
    /// In a folder for programs, and what it makes in the user's home: one of them is there.
    command: &'static str,
    folder: &'static str,
    /// Where it keeps its servers.
    file: &'static str,
}

const PROGRAMS: [Program; 5] = [
    Program {
        name: "Claude Code",
        command: "claude",
        folder: ".claude",
        file: ".claude.json",
    },
    Program {
        name: "Claude Desktop",
        command: "claude-desktop",
        folder: ".config/Claude",
        file: ".config/Claude/claude_desktop_config.json",
    },
    Program {
        name: "Codex",
        command: "codex",
        folder: ".codex",
        file: ".codex/config.toml",
    },
    Program {
        name: "OpenCode",
        command: "opencode",
        folder: ".config/opencode",
        file: ".config/opencode/opencode.json",
    },
    Program {
        name: "Antigravity",
        command: "antigravity",
        folder: ".config/Antigravity",
        file: ".gemini/config/mcp_config.json",
    },
];

impl Program {
    fn is_installed(&self, linux: &Linux) -> bool {
        let home = &linux.home;
        let mut paths = [
            format!("/usr/bin/{}", self.command).into(),
            home.join(".local/bin").join(self.command),
            home.join(self.folder),
        ]
        .into_iter();
        paths.any(|it| linux.host(&it).symlink_metadata().is_ok())
    }

    fn read(&self, linux: &Linux) -> io::Result<String> {
        match fs::read_to_string(linux.content(&linux.home.join(self.file))) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            text => text,
        }
    }

    /// The text of its file with our server or without, and what was there under that name.
    fn edit(&self, text: &str, add: bool) -> Option<(String, String)> {
        let end = if text.ends_with('\n') { "\n" } else { "" };
        if self.file.ends_with(".toml") {
            // Without a table of its own, which nothing can be added to.
            if text.lines().any(|it| it.starts_with("mcp_servers")) {
                return None;
            }
            let (mut new, mut old, mut is_ours) = (String::new(), String::new(), false);
            for line in text.split_inclusive('\n') {
                if let Some(table) = line.strip_prefix("[mcp_servers.") {
                    let rest = table.strip_prefix(NAME);
                    is_ours = rest.is_some_and(|it| it.starts_with([']', '.']));
                } else if line.starts_with('[') {
                    is_ours = false;
                }
                let part = if is_ours { &mut old } else { &mut new };
                part.push_str(line);
            }
            if add {
                new += &format!("\n[mcp_servers.{NAME}]\ncommand = \"{COMMAND}\"\n");
            } else if !old.is_empty() {
                new = new.trim_end().to_owned() + end;
            }
            return Some((new, old));
        }
        let mut all: Map<String, Value> = match text.trim() {
            "" => Map::new(),
            text => serde_json::from_str(text).ok()?,
        };
        let (key, server) = match self.name {
            // Version 2 has it a level deeper, but reads this too. Version 1 breaks with the other.
            "OpenCode" => ("mcp", json!({"type": "local", "command": [COMMAND]})),
            _ => ("mcpServers", json!({"command": COMMAND})),
        };
        let servers = all.entry(key).or_insert_with(|| json!({}));
        let servers = servers.as_object_mut()?;
        let old = servers.shift_remove(NAME);
        if add {
            servers.insert(NAME.into(), server);
        } else if servers.is_empty() {
            all.shift_remove(key);
        }
        let new = serde_json::to_string_pretty(&all).ok()? + end;
        Some((new, old.map_or(String::new(), |it| it.to_string())))
    }

    /// Add our server to its settings, or take it away.
    fn change(&self, add: bool) -> Result<(), &'static str> {
        let linux = Linux::new().ok_or(UNREADABLE)?;
        let text = self.read(&linux).map_err(|_| UNREADABLE)?;
        let (new, old) = self.edit(&text, add).ok_or(UNREADABLE)?;
        if add && !old.is_empty() {
            return Err(TAKEN);
        }
        let done = match self.name {
            // It writes the file whenever it runs, so our change could get lost.
            "Claude Code" => {
                let change = match add {
                    true => format!("add --scope user {NAME} -- {COMMAND}"),
                    false => format!("remove --scope user {NAME}"),
                };
                let script = format!("PATH=~/.local/bin:$PATH; claude mcp {change}");
                let mut process = arch(&script, Some(&linux.user));
                let status = process.stdin(Stdio::null()).status();
                status.is_ok_and(|it: ExitStatus| it.success())
            }
            _ => replace(&linux.content(&linux.home.join(self.file)), new).is_ok(),
        };
        done.then_some(()).ok_or(UNREADABLE)
    }
}

/// Those that are installed, and whether they have our server.
fn programs() -> Vec<(&'static Program, bool)> {
    let Some(linux) = Linux::new() else {
        return Vec::new();
    };
    let all = PROGRAMS.iter().filter(|it| it.is_installed(&linux));
    let all = all.map(|it| {
        let text = it.read(&linux).unwrap_or_default();
        let old = it.edit(&text, false).unwrap_or_default().1;
        (it, old.contains(COMMAND))
    });
    all.collect()
}

#[derive(Default)]
pub struct AgentsPage {
    all: Option<Vec<(&'static Program, bool)>>,
    /// They are read again after each change.
    read: Option<Receiver<(Vec<(&'static Program, bool)>, &'static str)>>,
    /// The one that was changed last, and how that went.
    changed: (&'static str, &'static str),
}

impl AgentsPage {
    pub fn show(&mut self, ui: &mut Ui, shared: &mut Shared) {
        if let Some((all, result)) = receive(&mut self.read) {
            self.all = Some(all);
            self.changed.1 = result;
        }
        if self.all.is_none() && self.read.is_none() {
            self.read = Some(on_thread(ui.ctx(), || (programs(), "")));
        }
        widgets::card(ui, |ui| {
            let mut may_ask = shared.agents.may_ask;
            widgets::row(ui, "Agents may ask to use your screen", |ui| {
                widgets::switch(ui, &mut may_ask);
            });
            if may_ask != shared.agents.may_ask {
                shared.agents.set_may_ask(may_ask);
            }
        });
        widgets::card(ui, |ui| {
            for (program, has) in self.all.iter().flatten() {
                widgets::row(ui, program.name, |ui| {
                    let button = Button::new(if *has { "Remove" } else { "Add" });
                    if ui.add_enabled(self.read.is_none(), button).clicked() {
                        let (program, add) = (*program, !has);
                        self.changed = (program.name, "One moment");
                        self.read = Some(on_thread(ui.ctx(), move || {
                            let result = program.change(add);
                            (programs(), result.err().unwrap_or("Restart it"))
                        }));
                    }
                    if self.changed.0 == program.name {
                        value(ui, self.changed.1);
                    }
                });
            }
            widgets::row(ui, "Command for other agents", |ui| value(ui, COMMAND));
        });
    }
}
