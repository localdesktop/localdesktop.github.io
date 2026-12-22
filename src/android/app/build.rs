use android_activity::AndroidApp;

use crate::android::{
    app::event_loop::EventLoopProxy,
    backend::{wayland::WaylandBackend, webview::WebviewBackend},
    proot::setup::setup,
};

pub struct PolarBearApp {
    pub frontend: PolarBearFrontend,
    pub backend: PolarBearBackend,
}

pub struct PolarBearFrontend {
    pub android_app: AndroidApp,
    pub proxy: EventLoopProxy,
}

pub enum PolarBearBackend {
    /// Use a webview to report setup progress to the user
    /// The setup progress should only be done once, when the user first installed the app
    WebView(WebviewBackend),

    /// Use a wayland compositor to render Linux GUI applications back to the Android Native Activity
    Wayland(WaylandBackend),
}

impl PolarBearApp {
    pub fn build(android_app: AndroidApp, proxy: EventLoopProxy) -> Self {
        Self {
            backend: setup(android_app.clone(), proxy.clone()),
            frontend: PolarBearFrontend { android_app, proxy },
        }
    }
}
