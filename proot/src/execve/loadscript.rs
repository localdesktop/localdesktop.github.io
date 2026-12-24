//! The load script format shared by the tracer (writer) and the loader (reader).
//! `core` only: the loader includes this file with `#[path]`.
//!
//! A script is a sequence of statements made of 64-bit words, each starting with its action,
//! followed by the NUL-terminated strings the statements point to. The tracer writes it below the
//! new stack pointer at the exit of a successful `execve` and passes its address in x0.
#![allow(dead_code)]

pub const OPEN: u64 = 1;
pub const MMAP_FILE: u64 = 2;
pub const MMAP_ANON: u64 = 3;
pub const STACK_EXEC: u64 = 4;
pub const START: u64 = 5;
pub const INSIDE: u64 = 6;

/// Closes the file opened by the previous `Open`, if any, and opens `path` (address of a
/// NUL-terminated host path) read-only.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Open {
    pub action: u64,
    pub path: u64,
}

/// `mmap(addr, length, prot, MAP_PRIVATE | MAP_FIXED, fd, offset)` of the open file
/// (`MMAP_FILE`, then the last `clear_length` bytes are zeroed) or anonymous (`MMAP_ANON`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Mmap {
    pub action: u64,
    pub addr: u64,
    pub length: u64,
    pub prot: u64,
    pub offset: u64,
    pub clear_length: u64,
}

/// Makes the stack page at `start` executable (`PT_GNU_STACK` with `PF_X`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct StackExec {
    pub action: u64,
    pub start: u64,
}

/// Prepares [`crate::fast::inside`]: maps the file at `path` (address of a NUL-terminated host path)
/// and a page of `page` bytes for stubs.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Inside {
    pub action: u64,
    pub path: u64,
    pub page: u64,
}

/// Closes the open file, fixes the auxiliary vector found above `stack_pointer`, names the
/// process after `execfn` and jumps to `entry_point` with `sp = stack_pointer`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Start {
    pub action: u64,
    pub stack_pointer: u64,
    pub entry_point: u64,
    pub at_phdr: u64,
    pub at_phent: u64,
    pub at_phnum: u64,
    pub at_entry: u64,
    pub at_base: u64,
    /// Address of the NUL-terminated path the guest passed to `execve` (`AT_EXECFN`).
    pub execfn: u64,
}

/// Number of words of a statement type.
pub const fn words<T>() -> usize {
    core::mem::size_of::<T>() / 8
}

impl Open {
    pub const fn encode(&self) -> [u64; 2] {
        [self.action, self.path]
    }
}

impl Mmap {
    pub const fn encode(&self) -> [u64; 6] {
        [
            self.action,
            self.addr,
            self.length,
            self.prot,
            self.offset,
            self.clear_length,
        ]
    }
}

impl StackExec {
    pub const fn encode(&self) -> [u64; 2] {
        [self.action, self.start]
    }
}

impl Inside {
    pub const fn encode(&self) -> [u64; 3] {
        [self.action, self.path, self.page]
    }
}

impl Start {
    pub const fn encode(&self) -> [u64; 9] {
        [
            self.action,
            self.stack_pointer,
            self.entry_point,
            self.at_phdr,
            self.at_phent,
            self.at_phnum,
            self.at_entry,
            self.at_base,
            self.execfn,
        ]
    }
}
