//! Android resource compiler: `AndroidManifest.xml` and a standard `res/` directory to the binary
//! formats an APK holds (AXML, `resources.arsc`) and the protobuf formats an AAB holds.

mod arsc;
mod config;
mod framework;
mod pb;
mod table;
mod value;
mod xml;

use std::path::Path;

use anyhow::{bail, Context, Result};

use table::Table;
use xml::{Node, ANDROID};

/// Values the build injects into the `<manifest>` element.
pub struct ManifestInfo {
    pub version_code: u32,
    pub version_name: String,
    /// Adds `android:debuggable="true"` to `<application>`.
    pub debuggable: bool,
}

pub struct Compiled {
    /// Binary XML `AndroidManifest.xml`.
    pub manifest: Vec<u8>,
    /// `resources.arsc`.
    pub arsc: Vec<u8>,
    /// Files under `res/` as `(path in the APK, contents)`: XML compiled to binary XML, others as is.
    pub files: Vec<(String, Vec<u8>)>,
    /// Protobuf `aapt.pb.XmlNode` of the manifest (AAB `base/manifest/AndroidManifest.xml`).
    pub manifest_pb: Vec<u8>,
    /// Protobuf `aapt.pb.ResourceTable` (AAB `base/resources.pb`).
    pub resources_pb: Vec<u8>,
    /// Files under `res/` for an AAB: XML compiled to protobuf `XmlNode`, others as is.
    pub files_pb: Vec<(String, Vec<u8>)>,
}

pub fn compile(manifest_xml: &str, res_dir: &Path, info: &ManifestInfo) -> Result<Compiled> {
    let mut manifest = xml::parse(manifest_xml).context("AndroidManifest.xml")?;
    if manifest.name != "manifest" {
        bail!("AndroidManifest.xml: the root element must be <manifest>");
    }
    let package = manifest.attrs.iter().find(|a| a.ns.is_empty() && a.name == "package");
    let package = package.context("AndroidManifest.xml: <manifest> has no `package` attribute")?.raw.clone();
    xml::set_attr(&mut manifest, ANDROID, "versionCode", &info.version_code.to_string());
    xml::set_attr(&mut manifest, ANDROID, "versionName", &info.version_name);
    if info.debuggable {
        let app = manifest.children.iter_mut().find_map(|c| match c {
            Node::Elem(e) if e.name == "application" => Some(e),
            _ => None,
        });
        xml::set_attr(app.context("AndroidManifest.xml has no <application>")?, ANDROID, "debuggable", "true");
    }

    let mut table = Table::load(res_dir, &package)?;
    for id in xml::new_ids(&manifest) {
        table.add_id(&id, "AndroidManifest.xml");
    }
    table.finish()?;
    let xml_files = std::mem::take(&mut table.files);
    let resolve = |r: &mut value::Ref| table.resolve(r);
    xml::link(&mut manifest, &resolve).context("AndroidManifest.xml")?;

    let (mut files, mut files_pb) = (vec![], vec![]);
    for mut f in xml_files {
        match &mut f.xml {
            Some(tree) => {
                xml::link(tree, &resolve).with_context(|| f.path.clone())?;
                files.push((f.path.clone(), xml::to_axml(tree, false)));
                files_pb.push((f.path, xml::to_pb(tree)));
            }
            None => {
                let data = std::fs::read(&f.src).with_context(|| format!("reading {}", f.src.display()))?;
                files.push((f.path.clone(), data.clone()));
                files_pb.push((f.path, data));
            }
        }
    }
    Ok(Compiled {
        manifest: xml::to_axml(&manifest, true),
        arsc: arsc::write(&table),
        files,
        manifest_pb: xml::to_pb(&manifest),
        resources_pb: table.to_pb(),
        files_pb,
    })
}

/// Protobuf `BundleConfig` for `BundleConfig.pb`.
pub fn bundle_config_pb() -> Vec<u8> {
    pb::bundle_config()
}

/// Protobuf `NativeLibraries` for `base/native.pb`, one directory per ABI (`arm64-v8a`...).
pub fn native_pb(abis: &[&str]) -> Vec<u8> {
    pb::native(abis)
}

/// Turns the text of `aapt2 dump resources android.jar` into the framework table this module
/// embeds (`framework.txt`).
pub fn gen_framework(dump: &str) -> Result<String> {
    framework::gen(dump)
}
