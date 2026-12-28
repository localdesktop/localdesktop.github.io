//! What comes from Android on its own: cards and sticks, and what other apps share.

use std::path::PathBuf;

use super::{
    drag::{Arrival, To},
    notices::Notices,
    Action, Shared, Shell,
};
use crate::android::{
    bridges::{self, Bridge},
    desktop::{
        android_apps,
        apps::{files, OurApp},
        session::quote,
        Desktop,
    },
    proot::desktops,
    shares::{self, Share},
};

impl Shell {
    /// Nobody sees the desktop.
    pub fn hidden(&mut self) {
        self.notices.read(&self.ctx, &mut self.shared, true);
    }
}

impl Desktop {
    pub fn bridges_changed(&mut self) {
        let shell = &mut self.shell;
        shell.shared.actions.extend(bridges::wished());
        for volume in bridges::new_volumes() {
            let name = volume.path.file_name().unwrap_or_default();
            let title = name.to_string_lossy().into_owned();
            let open = Action::Open(OurApp::Files(Some(volume.path)));
            let open = Action::Connect(Bridge::Files, Some(Box::new(open)));
            shell.notices.tell(&shell.ctx, title, vec![("Open", open)]);
            // The folder on the desktop may be there again.
            if let Some(icons) = &mut shell.icons {
                icons.look_again();
            }
        }
        shell.shared.settings.android_layout = bridges::keyboard_layout();
        shell.shared.entries.android = android_apps::all();
        shell.speak();
        shell.repaint();
    }

    pub fn refresh_android_apps(&self) {
        android_apps::refresh(&self.shell.shared);
    }

    /// Android doesn't tell about everything that changes in its folders.
    pub fn look_again(&mut self) {
        if let Some(icons) = &mut self.shell.icons {
            icons.look_again();
        }
    }

    /// One of Linux that Android showed.
    pub fn notice_clicked(&mut self, id: u32) {
        self.shell.notices.clicked(id, &mut self.shell.shared);
        self.shell.repaint();
    }

    pub fn returned(&mut self) {
        let shell = &mut self.shell;
        shell.notices.returned(&shell.ctx, &mut shell.shared);
        self.take_shares();
    }

    pub fn take_shares(&mut self) {
        let shell = &mut self.shell;
        for share in shares::take() {
            match share {
                Share::Files(files, opens) => {
                    let job = files::receive(&shell.ctx, files, "Downloads");
                    let place = self.server.pointer_screen().rect().center();
                    shell
                        .arrivals
                        .push(Arrival::new(job, To::User(opens), place));
                }
                Share::Text(text) => {
                    let mut words = text.split_whitespace();
                    let link =
                        words.find(|it| it.starts_with("https://") || it.starts_with("http://"));
                    let open = link.map(|it| ("Open", open(it)));
                    let title = "Ready to paste".into();
                    shell
                        .notices
                        .tell(&shell.ctx, title, open.into_iter().collect());
                }
            }
        }
        shell.repaint();
    }
}

/// With the app Linux has for it.
pub fn open(what: &str) -> Action {
    Action::Run(format!("xdg-open {}", quote(what)))
}

/// Shared files are here now.
pub fn received(
    ctx: &egui::Context,
    files: &[PathBuf],
    opens: bool,
    notices: &mut Notices,
    shared: &mut Shared,
) {
    let Some(first) = files.first() else {
        return;
    };
    let show = Action::Open(OurApp::Files(Some(first.clone())));
    let open = || open(&first.to_string_lossy());
    match files {
        // Another desktop has its own apps for files, and we don't run ours there.
        [_] if opens && desktops::chosen().command.is_none() => shared.actions.push(open()),
        [_] => {
            let name = first.file_name().unwrap_or_default().to_string_lossy();
            let actions = vec![("Open", open()), ("Show in Files", show)];
            notices.tell(ctx, format!("Received {name}"), actions);
        }
        _ => {
            let title = format!("Received {} files", files.len());
            notices.tell(ctx, title, vec![("Show in Files", show)]);
        }
    }
}
