use anyhow::Result;
use sha2::{Digest, Sha256};

use super::der::{oid, tlv, CTX0, INT, NULL, OCTETS, SEQ, SET};
use super::keys::{cert_info, Key};
use super::{zip, Data, Entry, SigningKey};

const CREATED_BY: &str = "Created-By: localdesktop-apk";
const SIGNED_DATA: &str = "1.2.840.113549.1.7.2";
const DATA: &str = "1.2.840.113549.1.7.1";
const SHA256: &str = "2.16.840.1.101.3.4.2.1";
const RSA: &str = "1.2.840.113549.1.1.1";
const ECDSA_SHA256: &str = "1.2.840.10045.4.3.2";

pub fn is_signature_file(name: &str) -> bool {
    let Some(file) = name.strip_prefix("META-INF/") else { return false };
    let upper = file.to_ascii_uppercase();
    !file.contains('/')
        && (upper == "MANIFEST.MF"
            || upper.starts_with("SIG-")
            || [".SF", ".RSA", ".DSA", ".EC"].iter().any(|ext| upper.ends_with(ext)))
}

/// `META-INF/MANIFEST.MF`, `<ALIAS>.SF` and `<ALIAS>.RSA` (or `.EC`) signing `entries`, as jarsigner
/// writes them.
pub fn sign(entries: &[Entry], key: &SigningKey) -> Result<Vec<Entry>> {
    let digests = zip::par_map(entries.len(), |i| {
        let mut h = Sha256::new();
        zip::for_each_block(&entries[i].data, |b| h.update(b))?;
        Ok(h.finalize())
    })?;
    let mut mf = Vec::new();
    attr(&mut mf, "Manifest-Version: 1.0");
    attr(&mut mf, CREATED_BY);
    mf.extend_from_slice(b"\r\n");
    let mut sections = Vec::new();
    for (e, digest) in entries.iter().zip(&digests) {
        if e.name.ends_with('/') {
            continue;
        }
        let start = mf.len();
        attr(&mut mf, &format!("Name: {}", e.name));
        attr(&mut mf, &format!("SHA-256-Digest: {}", base64(digest)));
        mf.extend_from_slice(b"\r\n");
        attr(&mut sections, &format!("Name: {}", e.name));
        attr(&mut sections, &format!("SHA-256-Digest: {}", base64(&Sha256::digest(&mf[start..]))));
        sections.extend_from_slice(b"\r\n");
    }
    let mut sf = Vec::new();
    attr(&mut sf, "Signature-Version: 1.0");
    attr(&mut sf, CREATED_BY);
    attr(&mut sf, &format!("SHA-256-Digest-Manifest: {}", base64(&Sha256::digest(&mf))));
    sf.extend_from_slice(b"\r\n");
    sf.extend(sections);

    let leaf = cert_info(&key.chain[0])?;
    let sha256 = tlv(SEQ, &[&oid(SHA256)]);
    let (ext, sig_alg) = match key.key {
        Key::Rsa(_) => ("RSA", tlv(SEQ, &[&oid(RSA), &[NULL, 0]])),
        Key::Ec(_) => ("EC", tlv(SEQ, &[&oid(ECDSA_SHA256)])),
    };
    let signature = key.key.sign(&sf)?;
    let signer = tlv(
        SEQ,
        &[&[INT, 1, 1], &tlv(SEQ, &[leaf.issuer, leaf.serial]), &sha256, &sig_alg, &tlv(OCTETS, &[&signature])],
    );
    let mut certs: Vec<&[u8]> = key.chain.iter().map(Vec::as_slice).collect();
    certs.sort();
    let signed_data = tlv(
        SEQ,
        &[&[INT, 1, 1], &tlv(SET, &[&sha256]), &tlv(SEQ, &[&oid(DATA)]), &tlv(CTX0, &certs), &tlv(SET, &[&signer])],
    );
    let pkcs7 = tlv(SEQ, &[&oid(SIGNED_DATA), &tlv(CTX0, &[&signed_data])]);

    let mut base: String = key
        .alias
        .chars()
        .take(8)
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_uppercase() } else { '_' })
        .collect();
    if base.is_empty() {
        base = "CERT".into();
    }
    let entry = |name: String, data| Entry { name, data: Data::Bytes(data), compress: true, align: 0 };
    Ok(vec![
        entry("META-INF/MANIFEST.MF".into(), mf),
        entry(format!("META-INF/{base}.SF"), sf),
        entry(format!("META-INF/{base}.{ext}"), pkcs7),
    ])
}

/// A manifest header line, wrapped at 72 bytes with continuation lines starting with a space.
fn attr(out: &mut Vec<u8>, line: &str) {
    let (mut rest, mut limit) = (line, 72);
    loop {
        let mut cut = rest.len().min(limit);
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        out.extend_from_slice(&rest.as_bytes()[..cut]);
        out.extend_from_slice(b"\r\n");
        rest = &rest[cut..];
        if rest.is_empty() {
            return;
        }
        out.push(b' ');
        limit = 71;
    }
}

fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() { ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}
