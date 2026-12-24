use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use p256::ecdsa::signature::Signer;
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey};
use rsa::{Pkcs1v15Sign, PrivateKey as RsaPrivateKey, PublicKey as RsaPublicKey};
use sha2::{Digest, Sha256};

use super::der::Reader;
use super::{jks, pkcs12, KeySource, SigningKey};

pub const WRONG_STORE_PASSWORD: &str = "wrong keystore password (or a corrupt keystore)";

const RSA_KEY: &str = "1.2.840.113549.1.1.1";
const EC_KEY: &str = "1.2.840.10045.2.1";

/// The public debug key, as `~/.android/debug.keystore` would hold it. Debug APKs from CI are
/// signed with it, so another key would stop them from upgrading in place.
const DEBUG_KEYSTORE: &[u8] = include_bytes!("debug.keystore");

pub struct Loaded {
    pub alias: String,
    /// PKCS#8 `PrivateKeyInfo`.
    pub key: Vec<u8>,
    pub certs: Vec<Vec<u8>>,
}

pub enum Key {
    Rsa(RsaPrivateKey),
    Ec(p256::ecdsa::SigningKey),
}

pub struct CertInfo<'a> {
    pub serial: &'a [u8],
    pub issuer: &'a [u8],
    pub subject: &'a [u8],
    pub spki: &'a [u8],
}

/// Raw DER of the interesting `TBSCertificate` fields.
pub fn cert_info(der: &[u8]) -> Result<CertInfo<'_>> {
    let mut tbs = Reader(der).seq()?.seq()?;
    if tbs.peek() == Some(0xa0) {
        tbs.any()?;
    }
    let serial = tbs.any()?.raw;
    tbs.any()?;
    let issuer = tbs.any()?.raw;
    tbs.any()?;
    let subject = tbs.any()?.raw;
    let spki = tbs.any()?.raw;
    Ok(CertInfo { serial, issuer, subject, spki })
}

impl SigningKey {
    pub fn load(source: &KeySource) -> Result<SigningKey> {
        let read = |path: &Path| fs::read(path).with_context(|| format!("cannot read keystore {}", path.display()));
        match source {
            KeySource::Debug => {
                let data = debug_keystore().map_or(Ok(DEBUG_KEYSTORE.to_vec()), |path| read(&path))?;
                keystore(&data, "android", Some("androiddebugkey"), None).context("cannot load the debug keystore")
            }
            KeySource::Keystore { path, store_password, alias, key_password } => {
                keystore(&read(path)?, store_password, alias.as_deref(), key_password.as_deref())
                    .with_context(|| format!("cannot load keystore {}", path.display()))
            }
        }
    }
}

fn debug_keystore() -> Option<PathBuf> {
    let dir = match std::env::var_os("ANDROID_USER_HOME") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?).join(".android"),
    };
    Some(dir.join("debug.keystore")).filter(|p| p.is_file())
}

fn keystore(data: &[u8], store_pw: &str, alias: Option<&str>, key_pw: Option<&str>) -> Result<SigningKey> {
    let loaded = match data.get(..4) {
        Some([0xfe, 0xed, 0xfe, 0xed]) => jks::load(data, store_pw, alias, key_pw)?,
        Some([0xce, 0xce, 0xce, 0xce]) => {
            bail!("JCEKS keystores are not supported, convert it with `keytool -importkeystore -deststoretype pkcs12`")
        }
        Some([0x30, ..]) => pkcs12::load(data, store_pw, alias, key_pw)?,
        _ => bail!("not a PKCS#12 or JKS keystore"),
    };
    let key = pkcs8(&loaded.key).with_context(|| format!("cannot read the private key of alias `{}`", loaded.alias))?;
    build(&loaded.alias, key, loaded.certs)
}

fn pkcs8(der: &[u8]) -> Result<Key> {
    let mut info = Reader(der).seq()?;
    info.uint()?;
    let (alg, _) = info.alg()?;
    Ok(match alg.as_str() {
        RSA_KEY => Key::Rsa(RsaPrivateKey::from_pkcs8_der(der).map_err(|e| anyhow!("{e}"))?),
        EC_KEY => Key::Ec(
            p256::ecdsa::SigningKey::from_pkcs8_der(der).map_err(|_| anyhow!("only P-256 EC keys are supported"))?,
        ),
        _ => bail!("unsupported key algorithm {alg}, only RSA and EC P-256 are supported"),
    })
}

fn build(alias: &str, key: Key, certs: Vec<Vec<u8>>) -> Result<SigningKey> {
    if certs.is_empty() {
        bail!("no certificate for the private key");
    }
    let leaf = certs.iter().find(|c| key.matches(c)).context("no certificate matches the private key")?;
    let mut chain = vec![leaf.clone()];
    loop {
        let cur = cert_info(chain.last().unwrap())?;
        if cur.issuer == cur.subject {
            break;
        }
        let next = certs.iter().find(|c| !chain.contains(c) && cert_info(c).is_ok_and(|i| i.subject == cur.issuer));
        match next {
            Some(c) => chain.push(c.clone()),
            None => break,
        }
    }
    Ok(SigningKey { key, chain, alias: alias.to_string() })
}

impl Key {
    fn matches(&self, cert: &[u8]) -> bool {
        let Ok(info) = cert_info(cert) else { return false };
        match self {
            Key::Rsa(k) => RsaPublicKey::from_public_key_der(info.spki).is_ok_and(|p| p == k.to_public_key()),
            Key::Ec(k) => p256::ecdsa::VerifyingKey::from_public_key_der(info.spki).is_ok_and(|p| &p == k.verifying_key()),
        }
    }

    /// SHA-256 then RSASSA-PKCS1-v1_5, or DER-encoded ECDSA.
    pub fn sign(&self, msg: &[u8]) -> Result<Vec<u8>> {
        Ok(match self {
            Key::Rsa(k) => k.sign(Pkcs1v15Sign::new::<Sha256>(), &Sha256::digest(msg))?,
            Key::Ec(k) => {
                let sig: p256::ecdsa::Signature = k.sign(msg);
                sig.to_der().as_bytes().to_vec()
            }
        })
    }
}
