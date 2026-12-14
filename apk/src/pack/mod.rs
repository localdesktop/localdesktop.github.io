//! Zip writing and signing: APKs (APK Signature Scheme v2) and AABs (JAR signing).

mod der;
mod jar;
mod jks;
mod keys;
mod pkcs12;
mod v2;
mod zip;

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub enum Data {
    Bytes(Vec<u8>),
    File(PathBuf),
}

pub struct Entry {
    /// Path inside the archive, `/`-separated.
    pub name: String,
    pub data: Data,
    /// Deflate it (otherwise stored).
    pub compress: bool,
    /// Alignment of a stored entry's data in the archive (4 for `resources.arsc`), 0 for none.
    pub align: u16,
}

/// Where the signing key comes from.
pub enum KeySource {
    /// `~/.android/debug.keystore` (PKCS#12 or JKS, password `android`, alias
    /// `androiddebugkey`) when it exists, otherwise the well-known debug key embedded here.
    Debug,
    /// A PKCS#12 or JKS keystore.
    Keystore { path: PathBuf, store_password: String, alias: Option<String>, key_password: Option<String> },
    /// A PEM file with a `PRIVATE KEY` (PKCS#8), `RSA PRIVATE KEY` or `EC PRIVATE KEY`, and its
    /// `CERTIFICATE` (plus any chain certificates).
    Pem(PathBuf),
}

pub struct SigningKey {
    key: keys::Key,
    /// DER certificates, the signer's first.
    chain: Vec<Vec<u8>>,
    alias: String,
}

impl SigningKey {
    pub fn load(source: &KeySource) -> Result<SigningKey> {
        keys::load(source)
    }
}

/// Writes a zip of `entries` to `out` and signs it with APK Signature Scheme v2.
pub fn write_apk(out: &Path, entries: Vec<Entry>, key: &SigningKey) -> Result<()> {
    create(out, |file| {
        let mut w = BufWriter::with_capacity(1 << 20, file);
        let zip = zip::write(&mut w, &entries)?;
        w.flush()?;
        let mut digests = v2::file_chunks(out, zip.entries_len)?;
        digests.extend(v2::chunks(&zip.cd));
        digests.extend(v2::chunks(&zip::eocd(zip.count, zip.cd.len(), zip.entries_len)?));
        let block = v2::signing_block(key, &digests)?;
        w.write_all(&block)?;
        w.write_all(&zip.cd)?;
        w.write_all(&zip::eocd(zip.count, zip.cd.len(), zip.entries_len + block.len() as u64)?)?;
        w.flush()?;
        Ok(())
    })
}

/// Writes a zip of `entries` to `out`, JAR-signed (`META-INF/MANIFEST.MF`, `.SF`, `.RSA`) when
/// a key is given, as Google Play requires for uploaded bundles.
pub fn write_aab(out: &Path, mut entries: Vec<Entry>, key: Option<&SigningKey>) -> Result<()> {
    if let Some(key) = key {
        entries.retain(|e| !jar::is_signature_file(&e.name));
        let signature = jar::sign(&entries, key)?;
        entries.splice(0..0, signature);
    }
    create(out, |file| {
        let mut w = BufWriter::with_capacity(1 << 20, file);
        let zip = zip::write(&mut w, &entries)?;
        w.write_all(&zip.cd)?;
        w.write_all(&zip::eocd(zip.count, zip.cd.len(), zip.entries_len)?)?;
        w.flush()?;
        Ok(())
    })
}

fn create(out: &Path, write: impl FnOnce(File) -> Result<()>) -> Result<()> {
    let file = File::create(out).with_context(|| format!("cannot create {}", out.display()))?;
    write(file).inspect_err(|_| {
        let _ = fs::remove_file(out);
    })
}
