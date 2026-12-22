pub mod core {
    pub mod config;
    pub mod wireless;
}

#[cfg(target_os = "android")]
pub mod android {
    pub mod accessibility;
    pub mod clipboard;
    pub mod external_display;
    pub mod wireless_audio;
    pub mod wireless_display;

    pub mod main;
    pub mod app {
        pub mod build;
        pub mod event_loop;
        pub mod run;
    }
    pub mod backend {
        pub mod pipewire_standalone_aaudio;
        pub mod wayland;
        pub mod webview;
    }
    pub mod proot {
        pub mod launch;
        pub mod process;
        pub mod setup;
    }
    pub mod utils {
        pub mod application_context;
        pub mod fullscreen_immersive;
        pub mod ndk;
        pub mod settings;
        pub mod webview;
    }
}
