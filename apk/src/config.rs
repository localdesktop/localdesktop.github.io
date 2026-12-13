//! The app being built: its Cargo package, `[package.metadata.android]` and AndroidManifest.xml.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use serde_json::Value;

use crate::native::Abi;

/// The repository root: this crate lives in `<root>/apk`.
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

pub struct Bins {
    pub manifest: PathBuf,
    pub bins: Vec<String>,
}

pub struct Project {
    pub root: PathBuf,
    /// Cargo package name, used for the output file name.
    pub name: String,
    /// Name of the app's cdylib (`lib<name>.so`, `android.app.lib_name`).
    pub lib_name: String,
    pub version: String,
    pub target_dir: PathBuf,
    /// Android package name, from the manifest.
    pub package: String,
    pub min_sdk: u32,
    pub manifest: PathBuf,
    pub res: PathBuf,
    pub java: PathBuf,
    pub dex: PathBuf,
    assets: Vec<PathBuf>,
    libs: Option<PathBuf>,
    pub bins: Vec<Bins>,
}

impl Project {
    pub fn load() -> Result<Project> {
        let root = root();
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let out = Command::new(cargo)
            .args(["metadata", "--no-deps", "--format-version", "1", "--manifest-path"])
            .arg(root.join("Cargo.toml"))
            .output()
            .context("running cargo metadata")?;
        if !out.status.success() {
            bail!("cargo metadata failed:\n{}", String::from_utf8_lossy(&out.stderr));
        }
        let meta: Value = serde_json::from_slice(&out.stdout)?;
        let pkg = &meta["packages"][0];
        let str_of = |v: &Value| v.as_str().map(str::to_owned);
        let name = str_of(&pkg["name"]).context("package name")?;
        let lib_name = pkg["targets"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|t| t["crate_types"].as_array().is_some_and(|k| k.iter().any(|k| k == "cdylib")))
            .and_then(|t| str_of(&t["name"]))
            .context("the app package has no cdylib target")?
            .replace('-', "_");
        let android = &pkg["metadata"]["android"];
        let path = |key: &str, default: &str| root.join(android[key].as_str().unwrap_or(default));
        let manifest = path("manifest", "src/android/AndroidManifest.xml");
        let (package, min_sdk) = read_manifest(&manifest)?;
        let bins = android["bins"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|b| {
                Ok(Bins {
                    manifest: root.join(b["manifest"].as_str().context("bins entry without manifest")?),
                    bins: b["bins"].as_array().context("bins entry without bins")?.iter().filter_map(str_of).collect(),
                })
            })
            .collect::<Result<_>>()?;
        Ok(Project {
            name,
            lib_name,
            version: str_of(&pkg["version"]).context("package version")?,
            target_dir: PathBuf::from(meta["target_directory"].as_str().context("target directory")?),
            package,
            min_sdk,
            res: path("res", "src/android/res"),
            java: path("java", "src/android/java"),
            dex: path("dex", "src/android/dex/classes.dex"),
            assets: android["assets"].as_array().into_iter().flatten().filter_map(|a| a.as_str()).map(|a| root.join(a)).collect(),
            libs: android["libs"].as_str().map(|l| root.join(l)),
            bins,
            manifest,
            root,
        })
    }

    /// `(major << 16 | minor << 8 | patch)` with a leading 1, as every release so far.
    pub fn version_code(&self) -> Result<u32> {
        let core = self.version.split(['-', '+']).next().unwrap();
        let parts: Vec<u32> = core.split('.').map(str::parse).collect::<Result<_, _>>().context("version is not x.y.z")?;
        let [major, minor, patch] = parts[..] else { bail!("version {} is not x.y.z", self.version) };
        if major > 255 || minor > 255 || patch > 255 {
            bail!("version {} has a part above 255", self.version);
        }
        Ok(1 << 24 | major << 16 | minor << 8 | patch)
    }

    /// Files to ship under `assets/`: `(name in assets/, path)`. Directories are added recursively.
    pub fn assets(&self) -> Result<Vec<(String, PathBuf)>> {
        let mut out = Vec::new();
        for a in &self.assets {
            let name = a.file_name().context("asset without a file name")?.to_string_lossy().into_owned();
            walk(a, &name, &mut out).with_context(|| format!("asset {}", a.display()))?;
        }
        Ok(out)
    }

    /// Prebuilt shared libraries for `abi` from the `libs` directory (`<libs>/<abi>/*.so`).
    pub fn prebuilt_libs(&self, abi: Abi) -> Result<Vec<PathBuf>> {
        let Some(dir) = &self.libs else { return Ok(Vec::new()) };
        let dir = dir.join(abi.name);
        if !dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut libs: Vec<PathBuf> = std::fs::read_dir(&dir)?
            .map(|e| e.map(|e| e.path()))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|p| p.extension().is_some_and(|e| e == "so"))
            .collect();
        libs.sort();
        Ok(libs)
    }
}

fn walk(path: &Path, name: &str, out: &mut Vec<(String, PathBuf)>) -> Result<()> {
    if path.is_dir() {
        let mut children: Vec<_> = std::fs::read_dir(path)?.collect::<Result<_, _>>()?;
        children.sort_by_key(|e| e.file_name());
        for c in children {
            walk(&c.path(), &format!("{name}/{}", c.file_name().to_string_lossy()), out)?;
        }
    } else if path.is_file() {
        out.push((name.to_owned(), path.to_path_buf()));
    } else {
        bail!("not found");
    }
    Ok(())
}

fn read_manifest(path: &Path) -> Result<(String, u32)> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let doc = roxmltree::Document::parse(&text).with_context(|| format!("parsing {}", path.display()))?;
    let root = doc.root_element();
    let package = root.attribute("package").context("<manifest> has no package attribute")?.to_owned();
    const ANDROID: &str = "http://schemas.android.com/apk/res/android";
    let min_sdk = root
        .children()
        .find(|n| n.has_tag_name("uses-sdk"))
        .and_then(|n| n.attribute((ANDROID, "minSdkVersion")))
        .context("<uses-sdk android:minSdkVersion> is missing")?
        .parse()
        .context("minSdkVersion is not a number")?;
    Ok((package, min_sdk))
}

/// Formats that are already compressed: stored as is, which also lets the app map them.
pub fn is_compressed(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "xz" | "gz" | "zst" | "bz2" | "zip" | "jar" | "png" | "jpg" | "jpeg" | "webp" | "gif" | "mp3" | "ogg" | "opus" | "mp4")
}
