use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::Result;
use sha2::{Digest, Sha256};

use super::keys::{cert_info, Key};
use super::{zip, SigningKey};

const CHUNK: usize = 1 << 20;
const V2_BLOCK_ID: u32 = 0x7109871a;
const PADDING_BLOCK_ID: u32 = 0x42726577;
const MAGIC: &[u8; 16] = b"APK Sig Block 42";
const RSA_PKCS1_SHA256: u32 = 0x0103;
const ECDSA_SHA256: u32 = 0x0201;

/// The 1 MiB chunk digests of the first `len` bytes of the file at `path`, computed in parallel.
pub fn file_chunks(path: &Path, len: u64) -> Result<Vec<[u8; 32]>> {
    zip::par_map(len.div_ceil(CHUNK as u64) as usize, |i| {
        let off = i as u64 * CHUNK as u64;
        let mut buf = vec![0; (len - off).min(CHUNK as u64) as usize];
        let mut f = File::open(path)?;
        f.seek(SeekFrom::Start(off))?;
        f.read_exact(&mut buf)?;
        Ok(chunk(&buf))
    })
}

fn chunk(data: &[u8]) -> [u8; 32] {
    Sha256::new().chain_update([0xa5]).chain_update((data.len() as u32).to_le_bytes()).chain_update(data).finalize().into()
}

pub fn chunks(data: &[u8]) -> impl Iterator<Item = [u8; 32]> + '_ {
    data.chunks(CHUNK).map(chunk)
}

fn lp(b: &[u8]) -> Vec<u8> {
    [&(b.len() as u32).to_le_bytes()[..], b].concat()
}

fn pair(id: u32, value: &[u8]) -> Vec<u8> {
    [&(value.len() as u64 + 4).to_le_bytes()[..], &id.to_le_bytes(), value].concat()
}

/// The APK Signing Block holding a v2 signature over the given chunk digests (entries, central
/// directory, then end of central directory), padded to a multiple of 4096 bytes like apksigner.
pub fn signing_block(key: &SigningKey, digests: &[[u8; 32]]) -> Result<Vec<u8>> {
    let mut h = Sha256::new();
    h.update([0x5a]);
    h.update((digests.len() as u32).to_le_bytes());
    for d in digests {
        h.update(d);
    }
    let digest = h.finalize();
    let alg = match key.key {
        Key::Rsa(_) => RSA_PKCS1_SHA256,
        Key::Ec(_) => ECDSA_SHA256,
    }
    .to_le_bytes();
    let certs: Vec<u8> = key.chain.iter().flat_map(|c| lp(c)).collect();
    let signed = [lp(&lp(&[&alg[..], &lp(&digest)].concat())), lp(&certs), lp(&[])].concat();
    let signature = key.key.sign(&signed)?;
    let spki = cert_info(&key.chain[0])?.spki;
    let signer = [lp(&signed), lp(&lp(&[&alg[..], &lp(&signature)].concat())), lp(spki)].concat();
    let mut pairs = pair(V2_BLOCK_ID, &lp(&lp(&signer)));
    let size = 8 + pairs.len() + 8 + 16;
    if !size.is_multiple_of(4096) {
        let mut pad = 4096 - size % 4096;
        if pad < 12 {
            pad += 4096;
        }
        pairs.extend(pair(PADDING_BLOCK_ID, &vec![0; pad - 12]));
    }
    let len = (pairs.len() as u64 + 8 + 16).to_le_bytes();
    Ok([&len[..], &pairs, &len, MAGIC].concat())
}
