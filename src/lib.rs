pub mod core {
    pub mod config;
    pub mod wireless;
}

#[cfg(target_os = "android")]
pub mod android {
    pub mod accessibility;
    pub mod bridges;
    pub mod camera;
    pub mod clipboard;
    pub mod controllers;
    pub mod device_lock;
    pub mod external_display;
    pub mod microphone;
    pub mod printing;
    pub mod shares;
    pub mod sound;
    pub mod wireless_display;

    pub mod main;
    pub mod app {
        pub mod build;
        pub mod event_loop;
        pub mod run;
    }
    pub mod desktop;
    pub mod proot {
        pub mod account;
        pub mod apps;
        pub mod desktops;
        pub mod packages;
        pub mod process;
        pub mod setup;
    }
    pub mod utils {
        pub mod application_context;
        pub mod ndk;
        pub mod settings;
    }
}
