use std::time::Instant;

use super::build::{PolarBearApp, PolarBearBackend};
use super::event_loop::{AppUserEvent, WindowEvent};
use crate::android::{
    accessibility, bridges, camera, clipboard,
    desktop::{android_apps, Desktop},
    external_display, printing,
    proot::setup::setup_time_zone,
    sound,
    utils::ndk::call_java,
    wireless_display,
};

impl PolarBearApp {
    /// The app's window is there to draw to.
    pub fn resumed(&mut self) {
        match self.backend {
            PolarBearBackend::WebView(ref page) => {
                accessibility::set_runtime_active(false);
                call_java(&self.android_app, "SetupWebView", "show", |env| {
                    Ok(vec![env.new_string(page)?.into()])
                });
            }
            PolarBearBackend::Desktop(ref mut desktop) => {
                call_java(&self.android_app, "KeyboardShortcutsPrompt", "show", |_| {
                    Ok(vec![false.into()])
                });
                call_java(&self.android_app, "Bridges", "watch", |_| Ok(vec![]));
                desktop.resume();
                desktop.returned();
                accessibility::set_runtime_active(true);
                external_display::start(&self.android_app);
                clipboard::look(&self.android_app);
                call_java(
                    &self.android_app,
                    "ClipboardProvider",
                    "receiveDrags",
                    |_| Ok(vec![]),
                );
                sound::play(&self.android_app);
                camera::set_visible(true);
                printing::print_waiting(&self.android_app);
                wireless_display::on_resumed(&self.android_app);
            }
        }
    }

    pub fn user_event(&mut self, event: AppUserEvent) {
        let desktop = match &mut self.backend {
            PolarBearBackend::Desktop(desktop) => desktop,
            PolarBearBackend::WebView(_) => {
                if let AppUserEvent::SetupFinished = event {
                    let desktop = Desktop::new(self.android_app.clone());
                    self.backend = PolarBearBackend::Desktop(desktop);
                    call_java(&self.android_app, "SetupWebView", "hide", |_| Ok(vec![]));
                    // Otherwise `InitWindow` does it when the user comes back.
                    if self.android_app.native_window().is_some() {
                        self.resumed();
                    }
                }
                return;
            }
        };

        match event {
            AppUserEvent::SetupFinished => {}
            AppUserEvent::Redraw(drawn) => desktop.draw_for(drawn),
            AppUserEvent::Key { scancode, pressed } => {
                desktop.handle(WindowEvent::Key { scancode, pressed })
            }
            AppUserEvent::ExternalDisplayChanged => {
                desktop.on_external_display();
                let on_phone = self.android_app.native_window().is_some();
                camera::set_visible(on_phone || desktop.is_trackpad());
            }
            AppUserEvent::ExternalPointer(event) => desktop.handle(WindowEvent::Pointer(event)),
            AppUserEvent::ReleaseInput => desktop.release_held(),
            AppUserEvent::KeyboardInset { covered, end } => {
                desktop.set_keyboard_inset(covered, end)
            }
            AppUserEvent::Typed { removed, text } => desktop.type_text(&removed, &text),
            AppUserEvent::Copied(types, secret) => desktop.copied(types, secret),
            AppUserEvent::Known(selection, content) => desktop.known(&selection, content),
            AppUserEvent::Dragged(drag) => desktop.android_drag(drag),
            AppUserEvent::Paste { text, at } => desktop.pasted(text, at),
            AppUserEvent::AndroidChanged => {
                setup_time_zone();
                android_apps::refresh(&self.android_app);
                bridges::refresh(&self.android_app, false);
            }
            AppUserEvent::Notice(id) => desktop.notice_clicked(id),
            AppUserEvent::Bridges => desktop.bridges_changed(),
            AppUserEvent::Shared => desktop.take_shares(),
            AppUserEvent::Agent(id, ask) => desktop.on_agent(id, ask),
            AppUserEvent::WirelessRedraw => desktop.redraw(),
        }
    }

    /// All events are handled. Returns when to call this again if nothing else happens.
    pub fn about_to_wait(&mut self) -> Option<Instant> {
        match &mut self.backend {
            PolarBearBackend::Desktop(desktop) => desktop.idle(),
            PolarBearBackend::WebView(_) => None,
        }
    }

    pub fn window_event(&mut self, event: WindowEvent) {
        if let WindowEvent::Focused(focused) = event {
            accessibility::set_focused(focused);
        }
        if let PolarBearBackend::Desktop(desktop) = &mut self.backend {
            if let WindowEvent::Focused(true) = event {
                clipboard::look(&self.android_app);
                bridges::refresh(&self.android_app, true);
            }
            desktop.handle(event);
        }
    }

    /// The app's window is about to go away.
    pub fn suspended(&mut self) {
        accessibility::set_runtime_active(false);

        if let PolarBearBackend::Desktop(desktop) = &mut self.backend {
            desktop.suspend();

            if desktop.is_trackpad() || wireless_display::is_running() {
                // Keep the desktop alive on the external/wireless display while the phone runs other apps.
                external_display::background(&self.android_app);
            } else {
                external_display::stop(&self.android_app);
                sound::pause(&self.android_app);
            }
            // The wireless display may have no viewer.
            camera::set_visible(desktop.is_trackpad());
        }
    }
}
