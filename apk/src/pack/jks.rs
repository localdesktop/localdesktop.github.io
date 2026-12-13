use anyhow::{anyhow, bail, Result};
use sha1::{Digest, Sha1};

use super::der::{Reader, OCTETS};
use super::keys::{Loaded, WRONG_STORE_PASSWORD};

const KEY_PROTECTOR: &str = "1.3.6.1.4.1.42.2.17.1.1";

struct In<'a>(&'a [u8]);

impl<'a> In<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.0.len() < n {
            bail!("truncated JKS keystore");
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.bytes(4)?.try_into()?))
    }

    fn utf(&mut self) -> Result<String> {
        let n = u16::from_be_bytes(self.bytes(2)?.try_into()?) as usize;
        Ok(String::from_utf8_lossy(self.bytes(n)?).into_owned())
    }

    fn blob(&mut self) -> Result<&'a [u8]> {
        let n = self.u32()? as usize;
        self.bytes(n)
    }
}

fn utf16(pw: &str) -> Vec<u8> {
    pw.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

pub fn load(data: &[u8], store_pw: &str, alias: Option<&str>, key_pw: Option<&str>) -> Result<Loaded> {
    if data.len() < 32 {
        bail!("truncated JKS keystore");
    }
    let (body, digest) = data.split_at(data.len() - 20);
    let check = Sha1::new().chain_update(utf16(store_pw)).chain_update(b"Mighty Aphrodite").chain_update(body).finalize();
    if check.as_slice() != digest {
        bail!(WRONG_STORE_PASSWORD);
    }
    let mut r = In(&body[4..]);
    let version = r.u32()?;
    if version != 1 && version != 2 {
        bail!("unsupported JKS version {version}");
    }
    let mut keys = Vec::new();
    for _ in 0..r.u32()? {
        let tag = r.u32()?;
        let name = r.utf()?;
        r.bytes(8)?;
        match tag {
            1 => {
                let key = r.blob()?;
                let mut chain = Vec::new();
                for _ in 0..r.u32()? {
                    if version == 2 {
                        r.utf()?;
                    }
                    chain.push(r.blob()?.to_vec());
                }
                keys.push((name, key, chain));
            }
            2 => {
                if version == 2 {
                    r.utf()?;
                }
                r.blob()?;
            }
            t => bail!("unsupported JKS entry type {t}"),
        }
    }

    let names = keys.iter().map(|k| k.0.as_str()).collect::<Vec<_>>().join(", ");
    let index = match alias {
        Some(a) => keys
            .iter()
            .position(|k| k.0.eq_ignore_ascii_case(a))
            .ok_or_else(|| anyhow!("alias `{a}` not found; key aliases in the keystore: {names}"))?,
        None if keys.is_empty() => bail!("the keystore holds no private key"),
        None => 0,
    };
    let (name, protected, chain) = keys.swap_remove(index);

    let mut epki = Reader(protected).seq()?;
    let (oid, _) = epki.alg()?;
    if oid != KEY_PROTECTOR {
        bail!("unsupported JKS key protection {oid}");
    }
    let p = epki.take(OCTETS)?;
    if p.len() < 40 {
        bail!("truncated JKS key");
    }
    let (salt, rest) = p.split_at(20);
    let (enc, check) = rest.split_at(rest.len() - 20);
    let key = key_pw
        .into_iter()
        .chain([store_pw])
        .find_map(|pw| unprotect(salt, enc, check, &utf16(pw)))
        .ok_or_else(|| anyhow!("wrong key password for alias `{name}`"))?;
    Ok(Loaded { alias: name, key, certs: chain })
}

fn unprotect(salt: &[u8], enc: &[u8], check: &[u8], pw: &[u8]) -> Option<Vec<u8>> {
    let mut d = salt.to_vec();
    let mut key = Vec::with_capacity(enc.len());
    for chunk in enc.chunks(20) {
        d = Sha1::new().chain_update(pw).chain_update(&d).finalize().to_vec();
        key.extend(chunk.iter().zip(&d).map(|(a, b)| a ^ b));
    }
    (Sha1::new().chain_update(pw).chain_update(&key).finalize().as_slice() == check).then_some(key)
}
