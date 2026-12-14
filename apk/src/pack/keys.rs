use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use p256::ecdsa::signature::Signer;
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey};
use rsa::{Pkcs1v15Sign, PrivateKey as RsaPrivateKey, PublicKey as RsaPublicKey};
use sha2::{Digest, Sha256};

use super::der::Reader;
use super::{jks, pkcs12, KeySource, SigningKey};

pub const WRONG_STORE_PASSWORD: &str = "wrong keystore password (or a corrupt keystore)";

const RSA_KEY: &str = "1.2.840.113549.1.1.1";
const EC_KEY: &str = "1.2.840.10045.2.1";

const DEBUG_PEM: &str = r#"-----BEGIN CERTIFICATE-----
MIIDeTCCAmGgAwIBAgIUCymsKTowQdR5TEv+vKSVjAWmYBowDQYJKoZIhvcNAQEL
BQAwTDELMAkGA1UEBhMCVVMxEzARBgNVBAgMClNvbWUtU3RhdGUxEDAOBgNVBAoM
B0FuZHJvaWQxFjAUBgNVBAMMDUFuZHJvaWQgRGVidWcwHhcNMjIwMTI4MTUyNjQ5
WhcNMzIwMTI2MTUyNjQ5WjBMMQswCQYDVQQGEwJVUzETMBEGA1UECAwKU29tZS1T
dGF0ZTEQMA4GA1UECgwHQW5kcm9pZDEWMBQGA1UEAwwNQW5kcm9pZCBEZWJ1ZzCC
ASIwDQYJKoZIhvcNAQEBBQADggEPADCCAQoCggEBANdFY1F564A3MzuCaTUGluti
pqLWr1o515BC8o42fIClqBWPcz3Hb4C56A6FLVq50gmFz+mMNGBqrgkT9RKICk+O
OV8hl0O/DzXM4COdfSdWZ1ZaNkFL1lboIAmfmTckWEymFj67gwqqpPy6dujteIn6
S28AbdHs2FAr1R+ciMoQ7ijxLSMq/JyYNSu/ldcvdzaevxiYMpcDZ6SMDTNn3eHs
D9w9iSkupVloUWx7ophdR0U2k2CFH3uEyDHC6L65K8aP+SQaN20IlmWftkwoRyum
cfzW/b9i77XnaT8PlrX1yjZ2ubeD7c/JyEVj2gd5B+OnkTmC+Mi0I+6Eke5vFVMC
AwEAAaNTMFEwHQYDVR0OBBYEFFVRccNTaUP2O9T8yrguVH4+CCSWMB8GA1UdIwQY
MBaAFFVRccNTaUP2O9T8yrguVH4+CCSWMA8GA1UdEwEB/wQFMAMBAf8wDQYJKoZI
hvcNAQELBQADggEBANbpPG3teQt/Z1ALsaIrsXOqpPKqVPCRp3w+hNzl/rleEpgm
zDIlyrLVDRzQyUFHhl9j1oJKPHzpE/1hy46rOZ509dqGqdfcDCTXjLi1O8JJ54wA
PdJ0h/8YPzh1md+GibZZYFimnFNoG9i6jQuEb4l5HIZLjJj02u+e4gpTD85LdOvw
S4jS/30KnuZVcr7TilrgOMMeP6GRzbBJ+/hXcfY2biSAu5pdEht2NV9SSKlIO3DD
ulXXz0+BJJ+PdVqTpPgHvbXbHktOD58srszwmLHHZJl5IfcBwJO0TNvad5lALBYI
kdxygt2CwyNOJUVd/nfQJ1O3YiwRkoVJ6on9Mnk=
-----END CERTIFICATE-----
-----BEGIN PRIVATE KEY-----
MIIEvwIBADANBgkqhkiG9w0BAQEFAASCBKkwggSlAgEAAoIBAQDXRWNReeuANzM7
gmk1BpbrYqai1q9aOdeQQvKONnyApagVj3M9x2+AuegOhS1audIJhc/pjDRgaq4J
E/USiApPjjlfIZdDvw81zOAjnX0nVmdWWjZBS9ZW6CAJn5k3JFhMphY+u4MKqqT8
unbo7XiJ+ktvAG3R7NhQK9UfnIjKEO4o8S0jKvycmDUrv5XXL3c2nr8YmDKXA2ek
jA0zZ93h7A/cPYkpLqVZaFFse6KYXUdFNpNghR97hMgxwui+uSvGj/kkGjdtCJZl
n7ZMKEcrpnH81v2/Yu+152k/D5a19co2drm3g+3PychFY9oHeQfjp5E5gvjItCPu
hJHubxVTAgMBAAECggEBAMAD45A0WOy30Bn/vAoRQ6LYDtzm8+hd+bpzDNnvHeS+
XoxEtT1g3EOND8GL5yWq4/+cfRTL+5gY7/2m8I3EDLZjnScO1lcWX+HUSgVan9zr
xCcRNp3NoHVKffE3i7nU0HImH2d7aGqmRZ4sUI5562/fc1OipVJ/mX8BagvVW2oo
RpThTUYC37T/X/kD0U/06pJzWmF3RAAhANk6+Z9VVX1kNsPEMBzoWTmhqb6dxiAc
Ayce8AslF8E0CmyMQ9HK7GwHCprENS7cIUMPG+vgrO5yFbGkIo4DrNTs2naA4f4S
iQvpNpGfRAfTdi4gV3YZoxfOOOhAh8A9RsAFrT8t6dECgYEA9hVWXHru1jlY1uiV
misILoSux+iE25HGqOdHuqF5vR5Ji1Z4iFE1UNAOtKaSbTDm0IccEBpTOkzL8A5f
BgRJRy+TjdE/ynzPgLLD/QnvGfdYarmr6H1xLKOlUY9vgUP2WAC4Zou9Jf/Ylbpg
BpfkXw0ebfhu1LGRXDj1sgqXAbsCgYEA3/Iuuq0YZy8msyc0Ap53mQgPjdqE2neo
xx7JHuXBGvVeCJ+zEzSg/rqWPNN4qpuHCc2ICb1nI5lkxJqimY30Em/Prpp9jMIK
wpeT/bPfOzITXyAOUIxRGqioTIv+ckyt+2t4x5qU+fWHBqWYTZb7EF3oJuipz9aZ
IoDwaKxd1UkCgYEArYNKC5daxI5XB+Gjarsg37wKiUZ4N2HIU9wQBZZKAoFSlf74
qhWopDyvwc0ZvggXF73MmcYWHSt9ONzJP7LSAHGZdwuuERaEMVjbPJY+k26GV2pn
vlyE6lbRAHtEwj6rek23uAab7ilCDAEIKF39VtAnPp9Hdo1l00MOauVwqHUCgYB9
FSsuj1ILCBYIiMQPFm3cptjxNXVxBNbbaQGS5WdHZHdCP9joyEOII7WYgdFrEXWK
byclsYmzI5FaErjxJY2G4rbQYm/vt84ExF8fnGD6Ek0pm6EDMmx2hG+EWckkFFo1
DOEoM9o0BwSFHOcFp2fRy3HIkbmPYeCkmfotrOC4KQKBgQC0OEniLk9PPhcaHO6/
Oo2xwWUq+TEN72jW5AV77xpykkAw3T4TeY5w84BZfCjOa4bYsvjvbjtn/DhtoDBj
TySd4PKKWF9XalNpbXmVQYtPU8huw1iwg+dV5llQG2pksFWDD2rglAEb2TEpwEvL
hmBjxp0mRtma4r/6hMJJzPdUmQ==
-----END PRIVATE KEY-----"#;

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

pub fn load(source: &KeySource) -> Result<SigningKey> {
    match source {
        KeySource::Debug => match debug_keystore() {
            Some(path) => keystore(&path, "android", Some("androiddebugkey"), None),
            None => pem(DEBUG_PEM),
        },
        KeySource::Keystore { path, store_password, alias, key_password } => {
            keystore(path, store_password, alias.as_deref(), key_password.as_deref())
        }
        KeySource::Pem(path) => fs::read_to_string(path)
            .map_err(anyhow::Error::from)
            .and_then(|text| pem(&text))
            .with_context(|| format!("cannot load signing key {}", path.display())),
    }
}

fn debug_keystore() -> Option<PathBuf> {
    let dir = match std::env::var_os("ANDROID_USER_HOME") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?).join(".android"),
    };
    Some(dir.join("debug.keystore")).filter(|p| p.is_file())
}

fn keystore(path: &Path, store_pw: &str, alias: Option<&str>, key_pw: Option<&str>) -> Result<SigningKey> {
    let load = || {
        let data = fs::read(path)?;
        let loaded = match data.get(..4) {
            Some([0xfe, 0xed, 0xfe, 0xed]) => jks::load(&data, store_pw, alias, key_pw)?,
            Some([0xce, 0xce, 0xce, 0xce]) => {
                bail!("JCEKS keystores are not supported, convert it with `keytool -importkeystore -deststoretype pkcs12`")
            }
            Some([0x30, ..]) => pkcs12::load(&data, store_pw, alias, key_pw)?,
            _ => bail!("not a PKCS#12 or JKS keystore"),
        };
        let key = pkcs8(&loaded.key).with_context(|| format!("cannot read the private key of alias `{}`", loaded.alias))?;
        build(&loaded.alias, key, loaded.certs)
    };
    load().with_context(|| format!("cannot load keystore {}", path.display()))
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

fn pem(text: &str) -> Result<SigningKey> {
    let mut key = None;
    let mut certs = Vec::new();
    let mut block: Option<(&str, String)> = None;
    for line in text.lines().map(str::trim) {
        if let Some(label) = line.strip_prefix("-----BEGIN ").and_then(|l| l.strip_suffix("-----")) {
            block = Some((label, String::new()));
        } else if line.starts_with("-----END ") {
            let Some((label, body)) = block.take() else { continue };
            let der = unbase64(&body)?;
            match label {
                "CERTIFICATE" => certs.push(der),
                "PRIVATE KEY" => key = Some(pkcs8(&der)?),
                "RSA PRIVATE KEY" => key = Some(Key::Rsa(RsaPrivateKey::from_pkcs1_der(&der).map_err(|e| anyhow!("{e}"))?)),
                "EC PRIVATE KEY" => {
                    let secret = p256::SecretKey::from_sec1_der(&der).map_err(|_| anyhow!("only P-256 EC keys are supported"))?;
                    key = Some(Key::Ec(secret.into()));
                }
                "ENCRYPTED PRIVATE KEY" => bail!("encrypted PEM private keys are not supported"),
                _ => {}
            }
        } else if let Some((_, body)) = &mut block {
            if line.contains(':') {
                bail!("encrypted PEM private keys are not supported");
            }
            body.push_str(line);
        }
    }
    build("CERT", key.context("no PRIVATE KEY block in the PEM file")?, certs)
}

fn unbase64(s: &str) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|&c| c != b'=' && !c.is_ascii_whitespace()) {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => bail!("bad base64 in PEM"),
        };
        acc = (acc << 6 | v as u32) & 0xffffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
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
