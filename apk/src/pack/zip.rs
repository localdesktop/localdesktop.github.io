use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Condvar, Mutex};
use std::thread;

use anyhow::{anyhow, bail, Context, Result};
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

struct Job {
    entry: usize,
    off: u64,
    len: u64,
    last: bool,
}

struct Piece {
    crc: Hasher,
    data: Vec<u8>,
}

struct Gate {
    entry: usize,
    base: usize,
    next: usize,
    stop: bool,
}

pub fn threads() -> usize {
    thread::available_parallelism().map_or(4, |n| n.get())
}

pub fn par_map<T: Send>(n: usize, f: impl Fn(usize) -> Result<T> + Sync) -> Result<Vec<T>> {
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<Result<T>>>> = (0..n).map(|_| Mutex::new(None)).collect();
    thread::scope(|s| {
        for _ in 0..threads().min(n) {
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
    let sizes = entries.iter().map(size).collect::<Result<Vec<_>>>()?;
    let mut jobs = Vec::new();
    let mut first = Vec::new();
    for (i, (e, &n)) in entries.iter().zip(&sizes).enumerate() {
        if n >= LIMIT {
            bail!("{} is larger than 4 GiB, which needs Zip64 (not supported)", e.name);
        }
        first.push(jobs.len());
        let step = if e.compress { PIECE } else { n.max(1) };
        let mut off = 0;
        loop {
            let len = step.min(n - off);
            jobs.push(Job { entry: i, off, len, last: off + len == n });
            off += len;
            if off == n {
                break;
            }
        }
    }
    first.push(jobs.len());

    let workers = threads();
    let window = workers * 4;
    let gate = (Mutex::new(Gate { entry: 0, base: 0, next: 0, stop: false }), Condvar::new());
    let (tx, rx) = mpsc::channel();
    thread::scope(|s| {
        for _ in 0..workers {
            let (tx, jobs, gate) = (tx.clone(), &jobs, &gate);
            s.spawn(move || loop {
                let j = {
                    let mut g = gate.0.lock().unwrap();
                    loop {
                        if g.stop || g.next == jobs.len() {
                            return;
                        }
                        if jobs[g.next].entry <= g.entry || g.next < g.base + window {
                            g.next += 1;
                            break g.next - 1;
                        }
                        g = gate.1.wait(g).unwrap();
                    }
                };
                let e = &entries[jobs[j].entry];
                let piece = run(e, &jobs[j]).with_context(|| format!("cannot pack {}", e.name));
                if tx.send((j, piece)).is_err() {
                    return;
                }
            });
        }
        drop(tx);
        let result = emit(out, entries, &sizes, &first, &gate, &rx);
        gate.0.lock().unwrap().stop = true;
        gate.1.notify_all();
        result
    })
}

fn run(e: &Entry, job: &Job) -> Result<Piece> {
    let mut crc = Hasher::new();
    if !e.compress {
        for_each_block(&e.data, |b| crc.update(b))?;
        return Ok(Piece { crc, data: Vec::new() });
    }
    let owned;
    let input = match &e.data {
        Data::Bytes(b) => &b[job.off as usize..(job.off + job.len) as usize],
        Data::File(p) => {
            let mut f = File::open(p)?;
            f.seek(SeekFrom::Start(job.off))?;
            let mut buf = vec![0; job.len as usize];
            f.read_exact(&mut buf)?;
            owned = buf;
            &owned
        }
    };
    crc.update(input);
    Ok(Piece { crc, data: deflate(input, job.last) })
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

fn emit(
    out: &mut impl Write,
    entries: &[Entry],
    sizes: &[u64],
    first: &[usize],
    gate: &(Mutex<Gate>, Condvar),
    rx: &mpsc::Receiver<(usize, Result<Piece>)>,
) -> Result<Zip> {
    let mut done: Vec<Option<Piece>> = (0..first[entries.len()]).map(|_| None).collect();
    let mut offset = 0u64;
    let mut cd = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        {
            let mut g = gate.0.lock().unwrap();
            g.entry = i;
            g.base = first[i];
        }
        gate.1.notify_all();
        let mut crc = Hasher::new();
        let mut pieces = Vec::new();
        for j in first[i]..first[i + 1] {
            while done[j].is_none() {
                let (k, piece) = rx.recv().map_err(|_| anyhow!("a compression thread died"))?;
                done[k] = Some(piece?);
            }
            let piece = done[j].take().unwrap();
            crc.combine(&piece.crc);
            pieces.push(piece.data);
        }
        let csize = if e.compress { pieces.iter().map(|p| p.len() as u64).sum() } else { sizes[i] };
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
            &crc.finalize().to_le_bytes(),
            &(csize as u32).to_le_bytes(),
            &(sizes[i] as u32).to_le_bytes(),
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
            if n != sizes[i] {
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
