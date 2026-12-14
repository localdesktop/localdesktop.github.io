use aes::{Aes128, Aes192, Aes256};
use anyhow::{anyhow, bail, Context, Result};
use cbc::cipher::{block_padding::Pkcs7, BlockCipherDecrypt, BlockModeDecrypt, InnerIvInit, KeyInit};
use des::{TdesEde2, TdesEde3};
use hmac::digest::{block_api::BlockSizeUser, Digest};
use hmac::{Mac, SimpleHmac};
use rc2::Rc2;
use sha1::Sha1;
use sha2::{Sha224, Sha256, Sha384, Sha512};

use super::der::{Reader, CTX0, INT, OCTETS, SET};
use super::keys::{Loaded, WRONG_STORE_PASSWORD};

const DATA: &str = "1.2.840.113549.1.7.1";
const ENCRYPTED_DATA: &str = "1.2.840.113549.1.7.6";
const KEY_BAG: &str = "1.2.840.113549.1.12.10.1.1";
const SHROUDED_KEY_BAG: &str = "1.2.840.113549.1.12.10.1.2";
const CERT_BAG: &str = "1.2.840.113549.1.12.10.1.3";
const SAFE_CONTENTS_BAG: &str = "1.2.840.113549.1.12.10.1.6";
const X509_CERT: &str = "1.2.840.113549.1.9.22.1";
const FRIENDLY_NAME: &str = "1.2.840.113549.1.9.20";
const LOCAL_KEY_ID: &str = "1.2.840.113549.1.9.21";

const PBES2: &str = "1.2.840.113549.1.5.13";
const PBKDF2: &str = "1.2.840.113549.1.5.12";
const PBE_SHA_RC2_128: &str = "1.2.840.113549.1.12.1.5";
const PBE_SHA_RC2_40: &str = "1.2.840.113549.1.12.1.6";
const PBE_SHA_3DES: &str = "1.2.840.113549.1.12.1.3";
const PBE_SHA_2DES: &str = "1.2.840.113549.1.12.1.4";
const AES128_CBC: &str = "2.16.840.1.101.3.4.1.2";
const AES192_CBC: &str = "2.16.840.1.101.3.4.1.22";
const AES256_CBC: &str = "2.16.840.1.101.3.4.1.42";
const DES3_CBC: &str = "1.2.840.113549.3.7";
const HMAC_SHA1: &str = "1.2.840.113549.2.7";
const HMAC_SHA224: &str = "1.2.840.113549.2.8";
const HMAC_SHA256: &str = "1.2.840.113549.2.9";
const HMAC_SHA384: &str = "1.2.840.113549.2.10";
const HMAC_SHA512: &str = "1.2.840.113549.2.11";
const SHA1: &str = "1.3.14.3.2.26";
const SHA224: &str = "2.16.840.1.101.3.4.2.4";
const SHA256: &str = "2.16.840.1.101.3.4.2.1";
const SHA384: &str = "2.16.840.1.101.3.4.2.2";
const SHA512: &str = "2.16.840.1.101.3.4.2.3";

struct KeyBag {
    name: Option<String>,
    id: Option<Vec<u8>>,
    der: Vec<u8>,
    encrypted: bool,
}

#[derive(Default)]
struct Bags {
    keys: Vec<KeyBag>,
    certs: Vec<(Option<Vec<u8>>, Vec<u8>)>,
}

pub fn load(data: &[u8], store_pw: &str, alias: Option<&str>, key_pw: Option<&str>) -> Result<Loaded> {
    let mut pfx = Reader(data).seq()?;
    pfx.uint()?;
    let mut auth = pfx.seq()?;
    let kind = auth.oid()?;
    if kind != DATA {
        bail!("unsupported PKCS#12 integrity mode {kind}");
    }
    let content = Reader(auth.take(CTX0)?).take(OCTETS)?;
    let has_mac = !pfx.is_empty();
    if has_mac {
        verify_mac(pfx.seq()?, content, store_pw)?;
    }
    let mut bags = Bags::default();
    let mut safes = Reader(content).seq()?;
    while !safes.is_empty() {
        let mut info = safes.seq()?;
        let kind = info.oid()?;
        let mut body = Reader(info.take(CTX0)?);
        match kind.as_str() {
            DATA => read_bags(body.take(OCTETS)?, &mut bags)?,
            ENCRYPTED_DATA => {
                let mut ed = body.seq()?;
                ed.uint()?;
                let mut eci = ed.seq()?;
                eci.oid()?;
                let alg = eci.seq()?;
                let plain = decrypt(alg, eci.take(0x80)?, store_pw)
                    .context(if has_mac { "cannot decrypt the certificates" } else { WRONG_STORE_PASSWORD })?;
                read_bags(&plain, &mut bags)?;
            }
            _ => {}
        }
    }

    let k = match alias {
        Some(a) => bags.keys.iter().find(|k| k.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(a))).ok_or_else(|| {
            let names: Vec<_> = bags.keys.iter().map(|k| k.name.as_deref().unwrap_or("(unnamed)")).collect();
            anyhow!("alias `{a}` not found; key aliases in the keystore: {}", names.join(", "))
        })?,
        None => bags.keys.first().context("the keystore holds no private key")?,
    };
    let alias = k.name.clone().unwrap_or_else(|| "key".into());
    let key = if k.encrypted {
        let mut epki = Reader(&k.der).seq()?;
        let (alg, data) = (epki.seq()?, epki.take(OCTETS)?);
        key_pw
            .into_iter()
            .chain([store_pw])
            .find_map(|pw| decrypt(alg, data, pw).ok().filter(|k| Reader(k).seq().is_ok()))
            .with_context(|| format!("wrong key password for alias `{alias}`"))?
    } else {
        k.der.clone()
    };
    let (mut certs, rest): (Vec<_>, Vec<_>) = bags.certs.into_iter().partition(|c| c.0.is_some() && c.0 == k.id);
    certs.extend(rest);
    Ok(Loaded { alias, key, certs: certs.into_iter().map(|c| c.1).collect() })
}

fn read_bags(data: &[u8], out: &mut Bags) -> Result<()> {
    let mut seq = Reader(data).seq()?;
    while !seq.is_empty() {
        let mut bag = seq.seq()?;
        let kind = bag.oid()?;
        let mut value = Reader(bag.take(CTX0)?);
        let (mut name, mut id) = (None, None);
        if let Some(attrs) = bag.opt(SET)? {
            let mut attrs = Reader(attrs);
            while !attrs.is_empty() {
                let mut attr = attrs.seq()?;
                let kind = attr.oid()?;
                let mut values = Reader(attr.take(SET)?);
                match kind.as_str() {
                    FRIENDLY_NAME => {
                        let units: Vec<u16> = values.take(0x1e)?.as_chunks::<2>().0.iter().map(|&c| u16::from_be_bytes(c)).collect();
                        name = Some(String::from_utf16_lossy(&units));
                    }
                    LOCAL_KEY_ID => id = Some(values.take(OCTETS)?.to_vec()),
                    _ => {}
                }
            }
        }
        match kind.as_str() {
            KEY_BAG | SHROUDED_KEY_BAG => {
                out.keys.push(KeyBag { name, id, der: value.any()?.raw.to_vec(), encrypted: kind == SHROUDED_KEY_BAG })
            }
            CERT_BAG => {
                let mut cert = value.seq()?;
                if cert.oid()? == X509_CERT {
                    out.certs.push((id, Reader(cert.take(CTX0)?).take(OCTETS)?.to_vec()));
                }
            }
            SAFE_CONTENTS_BAG => read_bags(value.any()?.raw, out)?,
            _ => {}
        }
    }
    Ok(())
}

fn verify_mac(mut mac: Reader, content: &[u8], password: &str) -> Result<()> {
    let mut info = mac.seq()?;
    let (alg, _) = info.alg()?;
    let expected = info.take(OCTETS)?;
    let salt = mac.take(OCTETS)?;
    let iterations = if mac.is_empty() { 1 } else { mac.uint()? };
    let pw = bmp(password);
    let ok = match alg.as_str() {
        SHA1 => hmac_ok::<Sha1>(&pw, salt, iterations, content, expected),
        SHA224 => hmac_ok::<Sha224>(&pw, salt, iterations, content, expected),
        SHA256 => hmac_ok::<Sha256>(&pw, salt, iterations, content, expected),
        SHA384 => hmac_ok::<Sha384>(&pw, salt, iterations, content, expected),
        SHA512 => hmac_ok::<Sha512>(&pw, salt, iterations, content, expected),
        _ => bail!("unsupported PKCS#12 MAC algorithm {alg}"),
    };
    if !ok {
        bail!(WRONG_STORE_PASSWORD);
    }
    Ok(())
}

fn hmac_ok<D: Digest + BlockSizeUser>(pw: &[u8], salt: &[u8], iterations: u64, content: &[u8], expected: &[u8]) -> bool {
    let key = kdf::<D>(pw, salt, 3, iterations, <D as Digest>::output_size());
    let mut mac = <SimpleHmac<D> as KeyInit>::new_from_slice(&key).expect("HMAC takes any key length");
    mac.update(content);
    mac.verify_slice(expected).is_ok()
}

/// RFC 7292 appendix B.2.
fn kdf<D: Digest + BlockSizeUser>(pw: &[u8], salt: &[u8], id: u8, iterations: u64, n: usize) -> Vec<u8> {
    let v = D::block_size();
    let fill = |s: &[u8]| s.iter().cycle().take(s.len().div_ceil(v) * v).copied().collect::<Vec<u8>>();
    let mut i = [fill(salt), fill(pw)].concat();
    let mut out = Vec::with_capacity(n);
    loop {
        let mut a = D::new().chain_update(vec![id; v]).chain_update(&i).finalize();
        for _ in 1..iterations {
            a = D::digest(&a);
        }
        out.extend_from_slice(&a);
        if out.len() >= n {
            out.truncate(n);
            return out;
        }
        let b: Vec<u8> = a.iter().cycle().take(v).copied().collect();
        for block in i.chunks_mut(v) {
            let mut carry = 1u16;
            for k in (0..v).rev() {
                let s = block[k] as u16 + b[k] as u16 + carry;
                block[k] = s as u8;
                carry = s >> 8;
            }
        }
    }
}

fn bmp(pw: &str) -> Vec<u8> {
    pw.encode_utf16().flat_map(u16::to_be_bytes).chain([0, 0]).collect()
}

fn decrypt(mut alg: Reader, data: &[u8], pw: &str) -> Result<Vec<u8>> {
    let oid = alg.oid()?;
    let mut params = alg.seq()?;
    if oid == PBES2 {
        let (kdf_oid, mut kdf_params) = params.alg()?;
        if kdf_oid != PBKDF2 {
            bail!("unsupported key derivation {kdf_oid}");
        }
        let mut p = kdf_params.seq()?;
        let salt = p.take(OCTETS)?;
        let iterations = p.uint()? as u32;
        let key_len = if p.peek() == Some(INT) { Some(p.uint()? as usize) } else { None };
        let prf = if p.is_empty() { HMAC_SHA1.to_string() } else { p.alg()?.0 };
        let (cipher, mut cipher_params) = params.alg()?;
        let iv = cipher_params.take(OCTETS)?;
        let len = match cipher.as_str() {
            AES128_CBC => 16,
            AES192_CBC | DES3_CBC => 24,
            AES256_CBC => 32,
            _ => bail!("unsupported cipher {cipher}"),
        };
        let mut key = vec![0; key_len.unwrap_or(len)];
        let pw = pw.as_bytes();
        match prf.as_str() {
            HMAC_SHA1 => pbkdf2::pbkdf2_hmac::<Sha1>(pw, salt, iterations, &mut key),
            HMAC_SHA224 => pbkdf2::pbkdf2_hmac::<Sha224>(pw, salt, iterations, &mut key),
            HMAC_SHA256 => pbkdf2::pbkdf2_hmac::<Sha256>(pw, salt, iterations, &mut key),
            HMAC_SHA384 => pbkdf2::pbkdf2_hmac::<Sha384>(pw, salt, iterations, &mut key),
            HMAC_SHA512 => pbkdf2::pbkdf2_hmac::<Sha512>(pw, salt, iterations, &mut key),
            _ => bail!("unsupported PBKDF2 PRF {prf}"),
        }
        return match cipher.as_str() {
            AES128_CBC => cbc_decrypt(Aes128::new_from_slice(&key)?, iv, data),
            AES192_CBC => cbc_decrypt(Aes192::new_from_slice(&key)?, iv, data),
            AES256_CBC => cbc_decrypt(Aes256::new_from_slice(&key)?, iv, data),
            _ => cbc_decrypt(TdesEde3::new_from_slice(&key)?, iv, data),
        };
    }
    let (key_len, rc2_bits) = match oid.as_str() {
        PBE_SHA_3DES => (24, 0),
        PBE_SHA_2DES => (16, 0),
        PBE_SHA_RC2_128 => (16, 128),
        PBE_SHA_RC2_40 => (5, 40),
        _ => bail!("unsupported PKCS#12 encryption {oid}"),
    };
    let salt = params.take(OCTETS)?;
    let iterations = params.uint()?;
    let pw = bmp(pw);
    let key = kdf::<Sha1>(&pw, salt, 1, iterations, key_len);
    let iv = kdf::<Sha1>(&pw, salt, 2, iterations, 8);
    match oid.as_str() {
        PBE_SHA_3DES => cbc_decrypt(TdesEde3::new_from_slice(&key)?, &iv, data),
        PBE_SHA_2DES => cbc_decrypt(TdesEde2::new_from_slice(&key)?, &iv, data),
        _ => cbc_decrypt(Rc2::new_with_eff_key_len(&key, rc2_bits), &iv, data),
    }
}

fn cbc_decrypt<C: BlockCipherDecrypt>(cipher: C, iv: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    let mut buf = data.to_vec();
    let n = cbc::Decryptor::inner_iv_slice_init(cipher, iv)
        .map_err(|_| anyhow!("bad IV"))?
        .decrypt_padded::<Pkcs7>(&mut buf)
        .map_err(|_| anyhow!("decryption failed"))?
        .len();
    buf.truncate(n);
    Ok(buf)
}
