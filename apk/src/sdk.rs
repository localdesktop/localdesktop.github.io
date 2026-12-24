//! Android SDK locations. Only `cargo apk run` (adb) and `cargo apk dex` (d8, android.jar) need
//! the SDK; building a package needs just the NDK, which is often in the SDK too.

use std::path::PathBuf;

use anyhow::{Context, Result};

fn sdk_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .into_iter()
        .filter_map(|v| std::env::var_os(v).map(PathBuf::from))
        .chain([home.join("Library/Android/sdk"), home.join("Android/Sdk"), home.join("AppData/Local/Android/Sdk")])
        .filter(|d| d.is_dir())
        .collect()
}

/// `<sdk>/<dir>/<name>` from the first SDK that has it, else `name` from PATH.
pub fn tool(dir: &str, name: &str) -> PathBuf {
    sdk_dirs().into_iter().map(|s| s.join(dir).join(name)).find(|p| p.exists()).unwrap_or_else(|| name.into())
}

/// The newest `<sdk>/<dir>/<version>/<file>`, versions compared numerically.
pub fn newest(dir: &str, file: &str) -> Result<PathBuf> {
    let mut found: Vec<(Vec<u32>, PathBuf)> = sdk_dirs()
        .into_iter()
        .filter_map(|s| std::fs::read_dir(s.join(dir)).ok())
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join(file).exists())
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let key = name.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
            (key, p.join(file))
        })
        .collect();
    found.sort();
    found.pop().map(|(_, p)| p).with_context(|| format!("no Android SDK {dir}/*/{file} found (set ANDROID_HOME)"))
}
