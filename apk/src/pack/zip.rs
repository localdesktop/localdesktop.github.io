use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread;

use anyhow::{bail, Context, Result};
use crc32fast::Hasher;
use flate2::{Compress, Compression, FlushCompress, Status};

use super::{Data, Entry};

const PIECE: u64 = 1 << 20;
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = (1 << 9) | (1 << 5) | 1;
const LIMIT: u64 = u32::MAX as u64;

pub struct Zip {
    pub entries_len: u64,
    pub cd: Vec<u8>,
    pub count: usize,
}

/// The results of `f(0..n)`, computed on every core.
pub fn par_map<T: Send>(n: usize, f: impl Fn(usize) -> Result<T> + Sync) -> Result<Vec<T>> {
    let threads = thread::available_parallelism().map_or(4, |n| n.get());
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<Result<T>>>> = (0..n).map(|_| Mutex::new(None)).collect();
    thread::scope(|s| {
        for _ in 0..threads.min(n) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n {
                    break;
                }
                *slots[i].lock().unwrap() = Some(f(i));
            });
        }
    });
    slots.into_iter().map(|s| s.into_inner().unwrap().unwrap()).collect()
}

pub fn for_each_block(data: &Data, mut f: impl FnMut(&[u8])) -> Result<u64> {
    match data {
        Data::Bytes(b) => {
            f(b);
            Ok(b.len() as u64)
        }
        Data::File(p) => {
            let mut file = File::open(p).with_context(|| format!("cannot open {}", p.display()))?;
            let mut buf = vec![0; PIECE as usize];
            let mut total = 0;
            loop {
                let n = file.read(&mut buf).with_context(|| format!("cannot read {}", p.display()))?;
                if n == 0 {
                    return Ok(total);
                }
                f(&buf[..n]);
                total += n as u64;
            }
        }
    }
}

fn size(e: &Entry) -> Result<u64> {
    match &e.data {
        Data::Bytes(b) => Ok(b.len() as u64),
        Data::File(p) => Ok(p.metadata().with_context(|| format!("cannot read {}", p.display()))?.len()),
    }
}

/// Writes the local headers and data of `entries`, compressing in parallel, and returns the
/// central directory.
pub fn write(out: &mut impl Write, entries: &[Entry]) -> Result<Zip> {
    if entries.len() > 0xffff {
        bail!("{} entries do not fit in a zip without Zip64", entries.len());
    }
    let mut names = HashSet::new();
    if let Some(e) = entries.iter().find(|e| !names.insert(e.name.as_str())) {
        bail!("duplicate archive entry {}", e.name);
    }
    let mut offset = 0u64;
    let mut cd = Vec::new();
    for e in entries {
        let size = size(e)?;
        if size >= LIMIT {
            bail!("{} is larger than 4 GiB, which needs Zip64 (not supported)", e.name);
        }
        let (crc, pieces) = pack(e, size).with_context(|| format!("cannot pack {}", e.name))?;
        let csize = if e.compress { pieces.iter().map(|p| p.len() as u64).sum() } else { size };
        let name = e.name.as_bytes();
        if name.len() > 0xffff {
            bail!("entry name too long: {}", e.name);
        }
        if offset > LIMIT || csize >= LIMIT {
            bail!("the archive is larger than 4 GiB, which needs Zip64 (not supported)");
        }

        let mut extra = Vec::new();
        if !e.compress && e.align > 1 {
            let a = e.align as u64;
            let pad = (a - (offset + 30 + name.len() as u64 + 6) % a) % a;
            extra.extend_from_slice(&0xd935u16.to_le_bytes());
            extra.extend_from_slice(&(2 + pad as u16).to_le_bytes());
            extra.extend_from_slice(&e.align.to_le_bytes());
            extra.resize(6 + pad as usize, 0);
        }
        let (version, method) = if e.compress { (20u16, 8u16) } else { (10, 0) };
        let flags: u16 = if e.name.is_ascii() { 0 } else { 0x800 };
        let common = [
            &version.to_le_bytes()[..],
            &flags.to_le_bytes(),
            &method.to_le_bytes(),
            &DOS_TIME.to_le_bytes(),
            &DOS_DATE.to_le_bytes(),
            &crc.to_le_bytes(),
            &(csize as u32).to_le_bytes(),
            &(size as u32).to_le_bytes(),
            &(name.len() as u16).to_le_bytes(),
        ]
        .concat();
        let header = [&0x04034b50u32.to_le_bytes()[..], &common, &(extra.len() as u16).to_le_bytes(), name, &extra].concat();
        out.write_all(&header)?;
        if e.compress {
            for p in &pieces {
                out.write_all(p)?;
            }
        } else {
            let mut err = Ok(());
            let n = for_each_block(&e.data, |b| {
                if err.is_ok() {
                    err = out.write_all(b);
                }
            })?;
            err?;
            if n != size {
                bail!("{} changed while it was being packed", e.name);
            }
        }
        cd.extend_from_slice(
            &[&0x02014b50u32.to_le_bytes()[..], &version.to_le_bytes(), &common, &[0; 12], &(offset as u32).to_le_bytes(), name]
                .concat(),
        );
        offset += header.len() as u64 + csize;
    }
    Ok(Zip { entries_len: offset, cd, count: entries.len() })
}

/// The checksum of an entry, and its compressed data in pieces unless it is stored.
fn pack(e: &Entry, size: u64) -> Result<(u32, Vec<Vec<u8>>)> {
    let mut crc = Hasher::new();
    if !e.compress {
        for_each_block(&e.data, |b| crc.update(b))?;
        return Ok((crc.finalize(), Vec::new()));
    }
    let count = size.div_ceil(PIECE).max(1);
    let pieces = par_map(count as usize, |i| {
        let off = i as u64 * PIECE;
        let len = PIECE.min(size - off) as usize;
        let owned;
        let input = match &e.data {
            Data::Bytes(b) => &b[off as usize..][..len],
            Data::File(p) => {
                let mut f = File::open(p)?;
                f.seek(SeekFrom::Start(off))?;
                let mut buf = vec![0; len];
                f.read_exact(&mut buf)?;
                owned = buf;
                &owned
            }
        };
        let mut crc = Hasher::new();
        crc.update(input);
        Ok((crc, deflate(input, off + PIECE >= size)))
    })?;
    let mut data = Vec::new();
    for (piece_crc, piece) in pieces {
        crc.combine(&piece_crc);
        data.push(piece);
    }
    Ok((crc.finalize(), data))
}

/// Raw deflate. Pieces other than the last end with a sync flush, so they concatenate into one
/// stream.
fn deflate(input: &[u8], last: bool) -> Vec<u8> {
    let mut c = Compress::new(Compression::default(), false);
    let mut out = Vec::with_capacity(input.len() / 2 + 1024);
    let flush = if last { FlushCompress::Finish } else { FlushCompress::Sync };
    loop {
        if out.capacity() - out.len() < 64 {
            out.reserve(out.capacity() / 2 + 1024);
        }
        let pos = c.total_in() as usize;
        let status = c.compress_vec(&input[pos..], &mut out, flush).expect("deflate cannot fail");
        let consumed = c.total_in() as usize == input.len();
        if status == Status::StreamEnd || !last && consumed && out.len() < out.capacity() {
            out.shrink_to_fit();
            return out;
        }
    }
}

pub fn eocd(count: usize, cd_len: usize, cd_offset: u64) -> Result<Vec<u8>> {
    if cd_offset + cd_len as u64 > LIMIT {
        bail!("the archive is larger than 4 GiB, which needs Zip64 (not supported)");
    }
    let count = (count as u16).to_le_bytes();
    Ok([
        &0x06054b50u32.to_le_bytes()[..],
        &[0; 4],
        &count,
        &count,
        &(cd_len as u32).to_le_bytes(),
        &(cd_offset as u32).to_le_bytes(),
        &[0; 2],
    ]
    .concat())
}
