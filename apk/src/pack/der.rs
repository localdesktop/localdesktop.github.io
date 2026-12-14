use anyhow::{bail, Context, Result};

pub const INT: u8 = 0x02;
pub const OCTETS: u8 = 0x04;
pub const NULL: u8 = 0x05;
pub const OID: u8 = 0x06;
pub const SEQ: u8 = 0x30;
pub const SET: u8 = 0x31;
pub const CTX0: u8 = 0xa0;

#[derive(Clone, Copy)]
pub struct Tlv<'a> {
    pub tag: u8,
    pub body: &'a [u8],
    pub raw: &'a [u8],
}

#[derive(Clone, Copy)]
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn peek(&self) -> Option<u8> {
        self.0.first().copied()
    }

    pub fn any(&mut self) -> Result<Tlv<'a>> {
        let b = self.0;
        if b.len() < 2 {
            bail!("truncated DER");
        }
        if b[0] & 0x1f == 0x1f {
            bail!("unsupported DER tag {:#04x}", b[0]);
        }
        let (len, hdr) = match b[1] {
            n if n < 0x80 => (n as usize, 2),
            0x80 => bail!("indefinite-length BER is not supported"),
            n => {
                let k = (n & 0x7f) as usize;
                if k > 4 || b.len() < 2 + k {
                    bail!("bad DER length");
                }
                (b[2..2 + k].iter().fold(0, |a, &x| a << 8 | x as usize), 2 + k)
            }
        };
        let end = hdr.checked_add(len).filter(|&e| e <= b.len()).context("truncated DER")?;
        self.0 = &b[end..];
        Ok(Tlv { tag: b[0], body: &b[hdr..end], raw: &b[..end] })
    }

    pub fn take(&mut self, tag: u8) -> Result<&'a [u8]> {
        let t = self.any()?;
        if t.tag != tag {
            bail!("unexpected DER tag {:#04x}, expected {:#04x}", t.tag, tag);
        }
        Ok(t.body)
    }

    pub fn opt(&mut self, tag: u8) -> Result<Option<&'a [u8]>> {
        if self.peek() == Some(tag) {
            self.take(tag).map(Some)
        } else {
            Ok(None)
        }
    }

    pub fn seq(&mut self) -> Result<Reader<'a>> {
        self.take(SEQ).map(Reader)
    }

    pub fn oid(&mut self) -> Result<String> {
        self.take(OID).map(oid_str)
    }

    pub fn uint(&mut self) -> Result<u64> {
        let b = self.take(INT)?;
        if b.is_empty() || b[0] & 0x80 != 0 {
            bail!("unsupported DER integer");
        }
        let b = if b.len() > 1 && b[0] == 0 { &b[1..] } else { b };
        if b.len() > 8 {
            bail!("unsupported DER integer");
        }
        Ok(b.iter().fold(0, |a, &x| a << 8 | x as u64))
    }

    /// An `AlgorithmIdentifier`: its OID and a reader over its parameters.
    pub fn alg(&mut self) -> Result<(String, Reader<'a>)> {
        let mut a = self.seq()?;
        Ok((a.oid()?, a))
    }
}

pub fn oid_str(b: &[u8]) -> String {
    let mut arcs = Vec::new();
    let mut v = 0u64;
    for &x in b {
        v = v << 7 | (x & 0x7f) as u64;
        if x & 0x80 == 0 {
            if arcs.is_empty() {
                let first = (v / 40).min(2);
                arcs.push(first);
                arcs.push(v - first * 40);
            } else {
                arcs.push(v);
            }
            v = 0;
        }
    }
    arcs.iter().map(u64::to_string).collect::<Vec<_>>().join(".")
}

pub fn tlv(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let len: usize = parts.iter().map(|p| p.len()).sum();
    let mut out = vec![tag];
    if len < 0x80 {
        out.push(len as u8);
    } else {
        let bytes = len.to_be_bytes();
        let skip = bytes.iter().take_while(|&&b| b == 0).count();
        out.push(0x80 | (bytes.len() - skip) as u8);
        out.extend_from_slice(&bytes[skip..]);
    }
    for p in parts {
        out.extend_from_slice(p);
    }
    out
}

pub fn oid(dotted: &str) -> Vec<u8> {
    let arcs: Vec<u64> = dotted.split('.').map(|a| a.parse().expect("bad OID")).collect();
    let mut body = Vec::new();
    for a in std::iter::once(arcs[0] * 40 + arcs[1]).chain(arcs[2..].iter().copied()) {
        let mut chunk = vec![(a & 0x7f) as u8];
        let mut a = a >> 7;
        while a > 0 {
            chunk.push(0x80 | (a & 0x7f) as u8);
            a >>= 7;
        }
        body.extend(chunk.iter().rev());
    }
    tlv(OID, &[&body])
}
