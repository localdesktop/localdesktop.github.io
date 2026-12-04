use std::{collections::HashMap, fs};

/// Reads the flat `key = "value"` file of the selected flavor (see `flavors/`) and hands every
/// value to the crate as a compile-time env var: `FLAVOR_ID`, `FLAVOR_ROOTFS_URL`, ...
fn main() {
    let lib_path = "./assets/libs/arm64-v8a";
    println!("cargo::rustc-link-search={}", lib_path);

    println!("cargo::rerun-if-env-changed=ANDROLOMIRI_FLAVOR");
    let flavor = std::env::var("ANDROLOMIRI_FLAVOR").unwrap_or_else(|_| "trixie".to_string());
    let path = format!("flavors/{flavor}.toml");
    println!("cargo::rerun-if-changed={path}");
    let content = fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("Unknown flavor `{flavor}`: {path} does not exist"));

    let values: HashMap<String, String> = content
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim().to_string(), value.trim().trim_matches('"').to_string()))
        .collect();

    for key in ["id", "label", "package", "distro", "apt_suite", "rootfs_url", "rootfs_dir"] {
        let value = values
            .get(key)
            .unwrap_or_else(|| panic!("{path} is missing `{key}`"));
        println!("cargo::rustc-env=FLAVOR_{}={}", key.to_uppercase(), value);
    }
}
