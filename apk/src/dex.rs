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

fn java_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for e in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let p = e?.path();
        if p.is_dir() {
            java_files(&p, out)?;
        } else if p.extension().is_some_and(|e| e == "java") {
            out.push(p);
        }
    }
    Ok(())
}

fn sources(project: &Project) -> Result<(Vec<PathBuf>, String)> {
    let mut files = Vec::new();
    if project.java.is_dir() {
        java_files(&project.java, &mut files)?;
    }
    files.sort();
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
    let (files, hash) = sources(project)?;
    if files.is_empty() {
        return Ok(());
    }
    let committed = std::fs::read_to_string(stamp(project)).unwrap_or_default();
    if committed.trim() == hash && project.dex.exists() {
        return Ok(());
    }
    if javac().is_none() || sdk::newest("build-tools", "d8").is_err() {
        bail!(
            "the Java sources in {} changed since {} was built, and javac or the SDK's d8 is missing \
             to rebuild it. Install a JDK and Android SDK build-tools, then run `cargo apk dex`",
            project.java.display(),
            project.dex.display()
        );
    }
    compile(project)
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
    let (files, hash) = sources(project)?;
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
        .args(&files)
        .status()?;
    if !status.success() {
        bail!("javac failed");
    }
    let mut class_files = Vec::new();
    collect(&classes, &mut class_files)?;
    let status = Command::new(d8)
        .args(["--min-api", &project.min_sdk.to_string(), "--lib"])
        .arg(&jar)
        .arg("--output")
        .arg(&out)
        .args(&class_files)
        .status()?;
    if !status.success() {
        bail!("d8 failed");
    }
    std::fs::copy(out.join("classes.dex"), &project.dex)?;
    std::fs::write(stamp(project), format!("{hash}\n"))?;
    eprintln!("Updated {} (commit it with the Java change)", project.dex.display());
    Ok(())
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for e in std::fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            collect(&p, out)?;
        } else if p.extension().is_some_and(|e| e == "class") {
            out.push(p);
        }
    }
    Ok(())
}
