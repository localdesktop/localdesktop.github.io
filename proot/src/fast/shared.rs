//! What the tracer tells [`super::inside`] about the guest. `core` only: the loader includes this
//! file with `#[path]`.
#![allow(dead_code)]

pub const PATH_MAX: usize = 4096;

/// Where the loader maps [`Shared`], read-only.
pub const SHARED_ADDRESS: u64 = 0x2d_0000_0000;
/// Where the loader maps an [`AREA`] for each thread id.
pub const AREAS_ADDRESS: u64 = 0x2e_0000_0000;
/// Behind the scratch memory (see [`crate::arch::SCRATCH_ADDRESS`]), where the loader puts [`Here`].
pub const HERE_ADDRESS: u64 = 0x2f_0100_0000;
/// Two paths and a stack.
pub const AREA: u64 = 16384;
/// A bit in the offset of buffers of the GPU that have a file of their own, for `mmap`.
pub const SHARED_MEMORY: u64 = 1 << 40;
/// Android's `pid_max`. Where there are more, of two threads with the same index one is slow.
pub const THREADS: usize = 32768;

/// Syscalls that can be answered without the tracer.
pub const NUMBERS: [u32; 16] = [
    29, 48, 56, 61, 78, 79, 80, 172, 174, 175, 176, 177, 222, 226, 291, 439,
];

/// [`NUMBERS`] as a set.
pub static NUMBER_BITS: [u64; 8] = {
    let mut bits = [0; 8];
    let mut i = 0;
    while i < NUMBERS.len() {
        bits[NUMBERS[i] as usize / 64] |= 1 << (NUMBERS[i] % 64);
        i += 1;
    }
    bits
};

/// How far behind its return address the entry returns when it answered the syscall.
pub const ANSWERED: u64 = 12;
/// The `brk` where a thread waits for the signals that were kept from it.
pub const SIGNALS: u16 = 0x7072;

/// What the loader tells the tracer, zero without [`super::inside`].
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Here {
    /// Address of the entry.
    pub entry: u64,
    /// A page for stubs near what the kernel maps from now on.
    pub stubs: u64,
}

#[repr(C)]
pub struct Text<const N: usize> {
    len: usize,
    bytes: [u8; N],
}

impl<const N: usize> Text<N> {
    pub fn get(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or_default()
    }

    /// `false` when it is too long.
    pub fn set(&mut self, text: &[u8]) -> bool {
        let Some(bytes) = self.bytes.get_mut(..text.len()) else {
            return false;
        };
        bytes.copy_from_slice(text);
        self.len = text.len();
        true
    }
}

#[repr(C)]
pub struct Shared {
    /// The ids the guest really runs as.
    pub real_uid: u32,
    pub real_gid: u32,
    /// Android 8 and 9 refuse it.
    pub statx: bool,
    /// See [`super::msm`].
    pub gpu: bool,
    /// The model to tell the guest, 0 for the real one.
    pub gpu_chip: u32,
    /// Host paths.
    pub rootfs: Text<PATH_MAX>,
    pub tmp_dir: Text<PATH_MAX>,
    /// Guest paths of the binds, each followed by a NUL.
    pub binds: Text<PATH_MAX>,
    pub threads: [Thread; THREADS],
}

/// Most supplementary groups of a [`Thread`], whose size is a power of two with them.
pub const GROUPS: usize = 20;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Thread {
    pub tid: u32,
    /// The tracer keeps signals from it, see [`SIGNALS`].
    pub signals: u32,
    pub uid: Ids,
    pub gid: Ids,
    /// The number of its process.
    pub pid: u32,
    /// More than [`GROUPS`]: ask the tracer.
    pub group_count: u32,
    pub groups: [u32; GROUPS],
}

/// Real, effective, saved and filesystem ids (all uids or all gids).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ids {
    pub r: u32,
    pub e: u32,
    pub s: u32,
    pub fs: u32,
}

impl Shared {
    pub fn binds(&self) -> impl Iterator<Item = &[u8]> {
        let binds = self.binds.get().split(|&byte| byte == 0);
        binds.filter(|bind| !bind.is_empty())
    }
}

/// The `/`-separated part of `path` behind `folder`, which has no `/` at its end.
pub fn below<'p>(folder: &[u8], path: &'p [u8]) -> Option<&'p [u8]> {
    path.strip_prefix(folder)
        .filter(|rest| matches!(rest, [] | [b'/', ..]))
}
