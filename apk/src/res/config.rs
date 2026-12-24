use anyhow::{bail, Result};

use super::pb::Pb;

/// The `ResTable_config` qualifiers that `src/android/res` uses. The field order is
/// `ResTable_config`'s too: the chunks of `resources.arsc` are sorted by it.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Config {
    density: u16,
    sdk: u16,
}

const DENSITIES: &[(&str, u16)] = &[
    ("ldpi", 120),
    ("mdpi", 160),
    ("tvdpi", 213),
    ("hdpi", 240),
    ("xhdpi", 320),
    ("xxhdpi", 480),
    ("xxxhdpi", 640),
    ("anydpi", 0xfffe),
    ("nodpi", 0xffff),
];

impl Config {
    /// Parses the qualifiers of a directory name (`anydpi-v26`).
    pub fn parse(qualifiers: &str) -> Result<Config> {
        let mut c = Config::default();
        for q in qualifiers.split('-').filter(|q| !q.is_empty()) {
            if let Some(d) = DENSITIES.iter().find(|d| d.0 == q) {
                c.density = d.1;
            } else if let Some(sdk) = q.strip_prefix('v').and_then(|v| v.parse().ok()) {
                c.sdk = sdk;
            } else {
                bail!("the qualifier `{q}` is not supported, only densities and API levels are");
            }
        }
        Ok(c)
    }

    /// The 64-byte `ResTable_config`.
    pub fn to_bin(self) -> [u8; 64] {
        let mut b = [0u8; 64];
        b[0] = 64;
        b[14..16].copy_from_slice(&self.density.to_le_bytes());
        b[24..26].copy_from_slice(&self.sdk.to_le_bytes());
        b
    }

    /// `ResTable_config::diff`, the `CONFIG_*` bits in which two configs differ.
    pub fn diff(&self, o: &Config) -> u32 {
        let density = if self.density != o.density { 0x0100 } else { 0 };
        let sdk = if self.sdk != o.sdk { 0x0400 } else { 0 };
        density | sdk
    }

    /// `aapt.pb.Configuration`.
    pub fn to_pb(self, pb: &mut Pb) {
        pb.uint(18, self.density as u64).uint(24, self.sdk as u64);
    }
}
