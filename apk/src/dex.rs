//! `classes.dex` is committed, so packages build without a JDK. Its sources' hash is committed
//! next to it: when the Java sources change, the build recompiles it if javac and d8 are around,
//! and otherwise says how to.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};

use crate::config::Project;
use crate::sdk;

fn stamp(project: &Project) -> PathBuf {
    project.dex.with_file_name("sources.sha256")
}

/// The files below `dir` with this extension, sorted.
fn files(dir: &Path, ext: &str) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let p = e?.path();
        if p.is_dir() {
            out.extend(files(&p, ext)?);
        } else if p.extension().is_some_and(|e| e == ext) {
            out.push(p);
        }
    }
    out.sort();
    Ok(out)
}

fn sources(project: &Project) -> Result<(Vec<PathBuf>, String)> {
    let files = files(&project.java, "java")?;
    let mut h = Sha256::new();
    for f in &files {
        h.update(f.strip_prefix(&project.java)?.to_string_lossy().replace('\\', "/").as_bytes());
        h.update([0]);
        h.update(std::fs::read(f)?);
        h.update([0]);
    }
    let hash = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok((files, hash))
}

pub fn ensure_fresh(project: &Project) -> Result<()> {
    let (_, hash) = sources(project)?;
    let committed = std::fs::read_to_string(stamp(project)).unwrap_or_default();
    if committed.trim() == hash && project.dex.exists() {
        return Ok(());
    }
    compile(project).with_context(|| {
        format!(
            "cannot rebuild {} for the changed Java sources (this needs a JDK and the Android SDK's build-tools)",
            project.dex.display()
        )
    })
}

fn javac() -> Option<PathBuf> {
    let name = if cfg!(windows) { "javac.exe" } else { "javac" };
    std::env::var_os("JAVA_HOME")
        .map(|h| PathBuf::from(h).join("bin").join(name))
        .filter(|p| p.exists())
        .or_else(|| Command::new(name).arg("-version").output().ok().filter(|o| o.status.success()).map(|_| name.into()))
}

/// Compiles the Java sources with javac and d8 into the committed `classes.dex`.
pub fn compile(project: &Project) -> Result<()> {
    let (java, hash) = sources(project)?;
    crate::step("Dexing");
    let javac = javac().context("javac not found (install a JDK or set JAVA_HOME)")?;
    let d8 = sdk::newest("build-tools", "d8")?;
    let jar = sdk::newest("platforms", "android.jar")?;
    let tmp = project.target_dir.join("apk/dex");
    let _ = std::fs::remove_dir_all(&tmp);
    let (classes, out) = (tmp.join("classes"), tmp.join("out"));
    std::fs::create_dir_all(&classes)?;
    std::fs::create_dir_all(&out)?;
    let status = Command::new(javac)
        .args(["-source", "8", "-target", "8", "-Xlint:-options", "-encoding", "UTF-8", "-bootclasspath"])
        .arg(&jar)
        .arg("-classpath")
        .arg(&jar)
        .arg("-d")
        .arg(&classes)
        .args(&java)
        .status()?;
    if !status.success() {
        bail!("javac failed");
    }
    let status = Command::new(d8)
        .args(["--min-api", &project.min_sdk.to_string(), "--lib"])
        .arg(&jar)
        .arg("--output")
        .arg(&out)
        .args(files(&classes, "class")?)
        .status()?;
    if !status.success() {
        bail!("d8 failed");
    }
    std::fs::copy(out.join("classes.dex"), &project.dex)?;
    std::fs::write(stamp(project), format!("{hash}\n"))?;
    eprintln!("Updated {} (commit it with the Java change)", project.dex.display());
    Ok(())
}
