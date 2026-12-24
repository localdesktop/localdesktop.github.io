//! Reading the ELF headers of a program or interpreter and turning its `PT_LOAD` segments into
//! the mappings the loader makes, as `fs/binfmt_elf.c` would.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;

use crate::errno::{Errno, Result};

const ELFCLASS64: u8 = 2;
const ELFDATA2LSB: u8 = 1;
const EM_AARCH64: u16 = 183;
pub const ET_EXEC: u16 = 2;
pub const ET_DYN: u16 = 3;

const PT_LOAD: u32 = 1;
const PT_INTERP: u32 = 3;
const PT_PHDR: u32 = 6;
const PT_GNU_STACK: u32 = 0x6474_e551;

const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;

const EHDR_SIZE: usize = 64;
const PHDR_SIZE: usize = 56;
/// The kernel refuses program header tables larger than this.
const MAX_PHDRS_SIZE: usize = 65536;

/// Where position-independent programs and interpreters are loaded (PRoot's arm64 choice):
/// above the loader, far below the kernel's mmap base.
pub const EXEC_PIC_ADDRESS: u64 = 0x30_0000_0000;
pub const INTERP_PIC_ADDRESS: u64 = 0x3f_0000_0000;

/// One `mmap` the loader makes. `anon` mappings have no file and no `offset`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mapping {
    pub addr: u64,
    pub length: u64,
    pub prot: u64,
    pub offset: u64,
    /// Bytes at the end of a file mapping to zero (the start of `.bss`).
    pub clear: u64,
    pub anon: bool,
}

/// What the loader needs to know about one ELF file, with addresses already relocated.
#[derive(Clone, Debug, Default)]
pub struct Image {
    /// Host path of the file.
    pub host: PathBuf,
    pub mappings: Vec<Mapping>,
    pub entry: u64,
    /// Address of the program headers in memory (`AT_PHDR`), 0 when they aren't mapped.
    pub phdr: u64,
    pub phnum: u64,
    /// `PT_INTERP`, up to its first NUL.
    pub interp: Option<Vec<u8>>,
    pub exec_stack: bool,
    /// Load bias: what was added to every address of the file.
    pub bias: u64,
}

#[derive(Clone, Copy)]
struct Phdr {
    kind: u32,
    flags: u32,
    offset: u64,
    vaddr: u64,
    filesz: u64,
    memsz: u64,
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(b[at..at + 2].try_into().unwrap())
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

pub fn is_elf(head: &[u8]) -> bool {
    head.starts_with(b"\x7fELF")
}

pub fn page_size() -> u64 {
    // SAFETY: sysconf has no preconditions.
    match unsafe { libc::sysconf(libc::_SC_PAGESIZE) } {
        n if n > 0 => n as u64,
        _ => crate::arch::PAGE_SIZE,
    }
}

impl Image {
    /// The first address behind its mappings.
    pub fn end(&self) -> u64 {
        self.mappings
            .iter()
            .map(|m| m.addr + m.length)
            .max()
            .unwrap_or(0)
    }
}

/// Parses an arm64 ELF executable or shared object whose first bytes are `head`, and lays it out
/// at `pic_base` if it is position independent. Anything else is `ENOEXEC`.
pub fn load(host: PathBuf, file: &File, head: &[u8], pic_base: u64) -> Result<Image> {
    if head.len() < EHDR_SIZE || !is_elf(head) || head[4] != ELFCLASS64 || head[5] != ELFDATA2LSB {
        return Err(Errno::ENOEXEC);
    }
    let kind = u16_at(head, 16);
    if (kind != ET_EXEC && kind != ET_DYN) || u16_at(head, 18) != EM_AARCH64 {
        return Err(Errno::ENOEXEC);
    }
    let entry = u64_at(head, 24);
    let phoff = u64_at(head, 32);
    let phentsize = u16_at(head, 54) as usize;
    let phnum = u16_at(head, 56) as usize;
    if phentsize != PHDR_SIZE || phnum == 0 || phnum * PHDR_SIZE > MAX_PHDRS_SIZE {
        return Err(Errno::ENOEXEC);
    }

    let mut table = vec![0u8; phnum * PHDR_SIZE];
    file.read_exact_at(&mut table, phoff)
        .map_err(|_| Errno::EIO)?;
    let phdrs: Vec<Phdr> = table
        .as_chunks::<PHDR_SIZE>()
        .0
        .iter()
        .map(|c| parse_phdr(c))
        .collect();

    let page = page_size();
    let mut image = Image {
        host,
        phnum: phnum as u64,
        ..Default::default()
    };
    let mut phdr_vaddr = None;
    for ph in &phdrs {
        match ph.kind {
            PT_LOAD => add_mappings(&mut image.mappings, ph, page)?,
            PT_INTERP if image.interp.is_none() => image.interp = Some(read_interp(file, ph)?),
            PT_PHDR => phdr_vaddr = Some(ph.vaddr),
            PT_GNU_STACK => image.exec_stack = ph.flags & PF_X != 0,
            _ => {}
        }
    }
    if image.mappings.is_empty() {
        return Err(Errno::ENOEXEC);
    }

    // Program headers in memory: PT_PHDR, else the PT_LOAD whose file range holds them.
    let phdr = phdr_vaddr.or_else(|| {
        phdrs
            .iter()
            .find(|ph| {
                let end = |a: u64, b: u64| a.saturating_add(b);
                ph.kind == PT_LOAD
                    && ph.offset <= phoff
                    && end(phoff, (phnum * PHDR_SIZE) as u64) <= end(ph.offset, ph.filesz)
            })
            .map(|ph| ph.vaddr + (phoff - ph.offset))
    });

    let bias = if kind == ET_DYN {
        pic_base.wrapping_sub(image.mappings[0].addr)
    } else {
        0
    };
    for m in &mut image.mappings {
        m.addr = m.addr.wrapping_add(bias);
    }
    image.bias = bias;
    image.entry = entry.wrapping_add(bias);
    image.phdr = phdr.map_or(0, |a| a.wrapping_add(bias));
    Ok(image)
}

fn parse_phdr(b: &[u8]) -> Phdr {
    Phdr {
        kind: u32_at(b, 0),
        flags: u32_at(b, 4),
        offset: u64_at(b, 8),
        vaddr: u64_at(b, 16),
        filesz: u64_at(b, 32),
        memsz: u64_at(b, 40),
    }
}

fn prot(flags: u32) -> u64 {
    let mut p = 0;
    if flags & PF_R != 0 {
        p |= libc::PROT_READ;
    }
    if flags & PF_W != 0 {
        p |= libc::PROT_WRITE;
    }
    if flags & PF_X != 0 {
        p |= libc::PROT_EXEC;
    }
    p as u64
}

/// A file mapping for `[vaddr, vaddr + filesz)` with the rest of its last page zeroed, then an
/// anonymous mapping for the remaining `.bss` pages.
fn add_mappings(out: &mut Vec<Mapping>, ph: &Phdr, page: u64) -> Result<()> {
    let mask = !(page - 1);
    if ph.memsz < ph.filesz || ph.vaddr % page != ph.offset % page {
        return Err(Errno::ENOEXEC);
    }
    let start = ph.vaddr & mask;
    let file_end = ph.vaddr.checked_add(ph.filesz).ok_or(Errno::ENOEXEC)?;
    let mem_end = ph.vaddr.checked_add(ph.memsz).ok_or(Errno::ENOEXEC)?;
    let prot = prot(ph.flags);
    let mut anon_start = start;
    if ph.filesz > 0 {
        let end = file_end.checked_add(page - 1).ok_or(Errno::ENOEXEC)? & mask;
        let clear = if ph.memsz > ph.filesz {
            end - file_end
        } else {
            0
        };
        out.push(Mapping {
            addr: start,
            length: end - start,
            prot,
            offset: ph.offset & mask,
            clear,
            anon: false,
        });
        anon_start = end;
    }
    let anon_end = mem_end.checked_add(page - 1).ok_or(Errno::ENOEXEC)? & mask;
    if anon_end > anon_start {
        out.push(Mapping {
            addr: anon_start,
            length: anon_end - anon_start,
            prot,
            offset: 0,
            clear: 0,
            anon: true,
        });
    }
    Ok(())
}

fn read_interp(file: &File, ph: &Phdr) -> Result<Vec<u8>> {
    if ph.filesz < 2 || ph.filesz > libc::PATH_MAX as u64 {
        return Err(Errno::ENOEXEC);
    }
    let mut buf = vec![0u8; ph.filesz as usize];
    file.read_exact_at(&mut buf, ph.offset)
        .map_err(|_| Errno::ENOEXEC)?;
    let len = buf.iter().position(|&b| b == 0).ok_or(Errno::ENOEXEC)?;
    buf.truncate(len);
    if buf.is_empty() {
        return Err(Errno::ENOEXEC);
    }
    Ok(buf)
}
