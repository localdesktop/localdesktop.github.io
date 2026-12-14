//! Cargo builds of the app library and the helper binaries, cross-compiled with the NDK (or, in
//! Termux on the phone itself, with the native toolchain).

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};
use serde_json::Value;

use crate::config::Project;

#[derive(Clone, Copy)]
pub struct Abi {
    /// Directory name under `lib/`.
    pub name: &'static str,
    pub triple: &'static str,
}

impl Abi {
    pub const ARM64: Abi = Abi { name: "arm64-v8a", triple: "aarch64-linux-android" };
}

pub struct Toolchain {
    /// `<ndk>/toolchains/llvm/prebuilt/<host>/bin`, or `None` when building on Android itself.
    ndk_bin: Option<PathBuf>,
    min_sdk: u32,
}

impl Toolchain {
    pub fn find(project: &Project) -> Result<Toolchain> {
        if cfg!(target_os = "android") {
            return Ok(Toolchain { ndk_bin: None, min_sdk: project.min_sdk });
        }
        let ndk = ndk_dir().context(
            "Android NDK not found. Install it (Android Studio SDK Manager, `sdkmanager ndk;28.2.13676358`, \
             or `brew install android-ndk`) or set ANDROID_NDK_HOME",
        )?;
        let host = if cfg!(target_os = "macos") {
            "darwin-x86_64"
        } else if cfg!(windows) {
            "windows-x86_64"
        } else {
            "linux-x86_64"
        };
        let bin = ndk.join("toolchains/llvm/prebuilt").join(host).join("bin");
        if !bin.is_dir() {
            bail!("{} is not an NDK for this host (no {})", ndk.display(), bin.display());
        }
        Ok(Toolchain { ndk_bin: Some(bin), min_sdk: project.min_sdk })
    }

    fn cargo(&self, abi: Abi, manifest: &Path) -> Command {
        let mut cmd = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        cmd.arg("build").arg("--manifest-path").arg(manifest).args(["--target", abi.triple, "--message-format=json-render-diagnostics"]);
        let key = abi.triple.replace('-', "_");
        let upper = key.to_uppercase();
        if let Some(bin) = &self.ndk_bin {
            let tool = |name: &str| bin.join(if cfg!(windows) { format!("{name}.cmd") } else { name.to_owned() });
            let clang = tool(&format!("{}{}-clang", abi.triple, self.min_sdk));
            cmd.env(format!("CARGO_TARGET_{upper}_LINKER"), &clang)
                .env(format!("CC_{key}"), &clang)
                .env(format!("CXX_{key}"), tool(&format!("{}{}-clang++", abi.triple, self.min_sdk)))
                .env(format!("AR_{key}"), bin.join("llvm-ar"));
        }
        // 16 KB page devices (Android 15+) need 16 KB aligned segments.
        let flags = std::env::var(format!("CARGO_TARGET_{upper}_RUSTFLAGS")).unwrap_or_default();
        cmd.env(format!("CARGO_TARGET_{upper}_RUSTFLAGS"), format!("{flags} -C link-arg=-Wl,-z,max-page-size=16384").trim());
        cmd
    }

    /// Builds the app's cdylib and returns its path.
    pub fn build_app(&self, project: &Project, abi: Abi, release: bool, features: Option<&str>) -> Result<PathBuf> {
        let mut cmd = self.cargo(abi, &project.root.join("Cargo.toml"));
        cmd.arg("--lib");
        if release {
            cmd.arg("--release");
        }
        if let Some(f) = features {
            cmd.args(["--features", f]);
        }
        let artifacts = run(cmd)?;
        artifacts
            .into_iter()
            .find(|a| a.kind == "cdylib" && a.name == project.lib_name)
            .map(|a| a.path)
            .with_context(|| format!("cargo built no lib{}.so", project.lib_name))
    }

    /// Builds the `[package.metadata.android] bins` (always optimised) and returns
    /// `(lib<bin>.so, path)` pairs: Android only executes files from the native library
    /// directory, and only packages files named like libraries there.
    pub fn build_bins(&self, project: &Project, abi: Abi) -> Result<Vec<(String, PathBuf)>> {
        let mut out = Vec::new();
        for b in &project.bins {
            let mut cmd = self.cargo(abi, &b.manifest);
            cmd.arg("--release");
            for bin in &b.bins {
                cmd.args(["--bin", bin]);
            }
            let artifacts = run(cmd)?;
            for bin in &b.bins {
                let a = artifacts
                    .iter()
                    .find(|a| a.kind == "bin" && a.name == bin.replace('-', "_"))
                    .with_context(|| format!("cargo built no {bin}"))?;
                out.push((format!("lib{}.so", bin.replace('-', "_")), a.path.clone()));
            }
        }
        Ok(out)
    }
}

struct Artifact {
    name: String,
    kind: String,
    path: PathBuf,
}

fn run(mut cmd: Command) -> Result<Vec<Artifact>> {
    let mut child = cmd.stdout(Stdio::piped()).spawn().context("running cargo")?;
    let mut artifacts = Vec::new();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let msg: Value = match serde_json::from_str(&line?) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if msg["reason"] != "compiler-artifact" {
            continue;
        }
        let name = msg["target"]["name"].as_str().unwrap_or_default().to_owned();
        let kinds = msg["target"]["kind"].as_array().cloned().unwrap_or_default();
        let files = msg["filenames"].as_array().cloned().unwrap_or_default();
        for kind in kinds.iter().filter_map(Value::as_str) {
            let path = match kind {
                "bin" => msg["executable"].as_str().map(PathBuf::from),
                "cdylib" => files.iter().filter_map(Value::as_str).find(|f| f.ends_with(".so")).map(PathBuf::from),
                _ => None,
            };
            if let Some(path) = path {
                artifacts.push(Artifact { name: name.replace('-', "_"), kind: kind.to_owned(), path });
            }
        }
    }
    if !child.wait()?.success() {
        bail!("cargo build failed");
    }
    Ok(artifacts)
}

fn ndk_dir() -> Option<PathBuf> {
    for var in ["ANDROID_NDK_HOME", "ANDROID_NDK_ROOT", "ANDROID_NDK", "NDK_HOME"] {
        if let Some(dir) = std::env::var_os(var).map(PathBuf::from).filter(|d| d.is_dir()) {
            return Some(dir);
        }
    }
    let mut candidates = Vec::new();
    for sdk in crate::sdk::sdk_dirs() {
        if let Ok(entries) = std::fs::read_dir(sdk.join("ndk")) {
            candidates.extend(entries.flatten().map(|e| e.path()));
        }
        candidates.push(sdk.join("ndk-bundle"));
    }
    candidates.retain(|d| d.join("toolchains").is_dir());
    candidates.sort_by_key(|d| version_key(d));
    candidates.pop().or_else(|| {
        ["/opt/homebrew/share/android-ndk", "/usr/local/share/android-ndk", "/opt/android-ndk"]
            .into_iter()
            .map(PathBuf::from)
            .find(|d| d.join("toolchains").is_dir())
    })
}

fn version_key(dir: &Path) -> Vec<u32> {
    dir.file_name().unwrap_or_default().to_string_lossy().split('.').map(|p| p.parse().unwrap_or(0)).collect()
}
