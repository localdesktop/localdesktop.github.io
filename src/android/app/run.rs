use std::time::Instant;

use super::build::{PolarBearApp, PolarBearBackend};
use super::event_loop::{AppUserEvent, WindowEvent};
use crate::android::{
    accessibility,
    backend::{
        wayland::{
            handle, idle, on_external_display, on_external_pointer, set_keyboard_inset,
            WaylandBackend,
        },
        webview::ErrorVariant,
    },
    clipboard, external_display,
    proot::launch::launch,
    sound,
    utils::ndk::call_java,
    wireless_display,
};

impl PolarBearApp {
    /// The app's window is there to draw to.
    pub fn resumed(&mut self) {
        match self.backend {
            PolarBearBackend::WebView(ref mut backend) => {
                accessibility::set_runtime_active(false);
                let url = match backend.error {
                    ErrorVariant::None => {
                        let port = backend.socket_port;
                        format!("file:///android_asset/setup-progress.html?port={}", port)
                    }
                    ErrorVariant::Unsupported => {
                        format!("file:///android_asset/unsupported.html")
                    }
                };
                call_java(&self.android_app, "SetupWebView", "show", |env| {
                    Ok(vec![env.new_string(&url)?.into()])
                });
            }
            PolarBearBackend::Wayland(ref mut backend) => {
                accessibility::show_keyboard_shortcuts_prompt(&self.android_app);
                on_external_display(backend);
                accessibility::set_runtime_active(true);
                external_display::start(&self.android_app);
                launch();
                clipboard::start(self.android_app.clone());
                sound::play(&self.android_app);
                wireless_display::on_resumed(self.android_app.clone());
            }
        }
    }

    pub fn user_event(&mut self, event: AppUserEvent) {
        let backend = match &mut self.backend {
            PolarBearBackend::Wayland(backend) => backend,
            PolarBearBackend::WebView(_) => {
                if let AppUserEvent::SetupFinished = event {
                    let backend = WaylandBackend::new(self.android_app.clone());
                    self.backend = PolarBearBackend::Wayland(backend);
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
            AppUserEvent::Key { scancode, pressed } => {
                handle(WindowEvent::Key { scancode, pressed }, backend)
            }
            AppUserEvent::ExternalDisplayChanged => on_external_display(backend),
            AppUserEvent::ExternalPointer(event) => on_external_pointer(backend, event),
            AppUserEvent::KeyboardInset(inset) => set_keyboard_inset(backend, inset),
            AppUserEvent::KeyboardRequested => {
                if backend.window_visible() {
                    external_display::show_keyboard(&self.android_app);
                }
            }
            AppUserEvent::WirelessRedraw => handle(WindowEvent::Redraw, backend),
        }
    }

    /// All events are handled. Returns when to call this again if nothing else happens.
    pub fn about_to_wait(&mut self) -> Option<Instant> {
        match &mut self.backend {
            PolarBearBackend::Wayland(backend) => idle(backend),
            PolarBearBackend::WebView(_) => None,
        }
    }

    pub fn window_event(&mut self, event: WindowEvent) {
        if let WindowEvent::Focused(focused) = event {
            accessibility::set_focused(focused);
        }
        if let PolarBearBackend::Wayland(backend) = &mut self.backend {
            handle(event, backend);
        }
    }

    /// The app's window is about to go away.
    pub fn suspended(&mut self) {
        accessibility::set_runtime_active(false);

        if let PolarBearBackend::Wayland(backend) = &mut self.backend {
            handle(WindowEvent::Focused(false), backend);

            if backend.is_trackpad() || wireless_display::is_running() {
                // Keep the desktop alive on the external/wireless display while the phone runs other apps.
                external_display::background(&self.android_app);
            } else {
                external_display::stop(&self.android_app);
                sound::pause(&self.android_app);
            }
        }
    }
}
