use android_activity::AndroidApp;

use crate::android::{
    backend::{wayland::WaylandBackend, webview::WebviewBackend},
    proot::setup::setup,
};

pub struct PolarBearApp {
    pub android_app: AndroidApp,
    pub backend: PolarBearBackend,
}

pub enum PolarBearBackend {
    /// Use a webview to report setup progress to the user
    /// The setup progress should only be done once, when the user first installed the app
    WebView(WebviewBackend),

    /// Use a wayland compositor to render Linux GUI applications back to the Android Native Activity
    Wayland(WaylandBackend),
}

impl PolarBearApp {
    pub fn build(android_app: AndroidApp) -> Self {
        Self {
            backend: setup(android_app.clone()),
            android_app,
        }
    }
}
