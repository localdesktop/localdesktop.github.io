use android_activity::AndroidApp;

use crate::android::{
    desktop::{probe_mali_early, Desktop},
    proot::setup::setup,
};

pub struct PolarBearApp {
    pub android_app: AndroidApp,
    pub backend: PolarBearBackend,
}

pub enum PolarBearBackend {
    /// A page of ours: the setup screen, or why there is none.
    WebView(String),

    Desktop(Desktop),
}

impl PolarBearApp {
    pub fn build(android_app: AndroidApp) -> Self {
        probe_mali_early();
        Self {
            backend: setup(android_app.clone()),
            android_app,
        }
    }
}
