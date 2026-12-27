//! Answers what Mesa's Snapdragon drivers ask Linux's GPU driver (`msm`) with Android's (`kgsl`), so
//! that the guest's own Mesa works on `/dev/kgsl-3d0` (see [`crate::gpu`]).
//!
//! The id `kgsl` has for a buffer is its handle, and its offset for `mmap` as well. A queue is a
//! context of `kgsl`, and a fence is a timestamp of that. Only what `kgsl` doesn't have is kept
//! here: syncobjs, and the memory of buffers that other processes use, which `kgsl` takes but
//! doesn't give.

use core::ffi::CStr;
use core::mem::{size_of, size_of_val, zeroed};
use core::ptr::{addr_of, addr_of_mut, read_volatile};
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst};

use crate::inside::copy;
use crate::shared::{Thread, AREA, SHARED_MEMORY};
use crate::{failed, syscall};

const FCNTL: u64 = 25;
const IOCTL: u64 = 29;
const OPENAT: u64 = 56;
const CLOSE: u64 = 57;
const PPOLL: u64 = 73;
const FSTAT: u64 = 80;
const FUTEX: u64 = 98;
const CLOCK_GETTIME: u64 = 113;
const MUNMAP: u64 = 215;
const MMAP: u64 = 222;
const PRLIMIT64: u64 = 261;

const F_DUPFD_CLOEXEC: u64 = 1030;
const O_CLOEXEC: u64 = 0o2000000;
const O_RDWR_CLOEXEC: u32 = 0o2000002;
const FUTEX_WAIT_PRIVATE: u64 = 128;
const FUTEX_WAKE_PRIVATE: u64 = 129;
const POLLIN: u32 = 1;
const POLLOUT: u32 = 4;
const PROT_READ_WRITE: u64 = 3;
const MAP_SHARED: u64 = 1;
const RLIMIT_NOFILE: u64 = 7;
const MAP_PRIVATE_ANONYMOUS: u64 = 0x22;

const ENOENT: i64 = -2;
const EINTR: i64 = -4;
const EFAULT: i64 = -14;
const EINVAL: i64 = -22;
const EMFILE: i64 = -24;
const ETIME: i64 = -62;
const ETIMEDOUT: i64 = -110;

/// Longest a syscall here blocks: signals wait for it.
const SLICE: u64 = 10_000_000;

type Result<T = ()> = core::result::Result<T, i64>;

/// A structure for the request `REQUEST`.
trait Call {
    const REQUEST: u64;
}

const fn request<T>(direction: u64, kind: u8, number: u64) -> u64 {
    direction << 30 | (size_of::<T>() as u64) << 16 | (kind as u64) << 8 | number
}

macro_rules! structures {
    ($($name:ident $(= $direction:literal $kind:literal $number:literal)? {
        $($field:ident: $type:ty),* $(,)?
    })*) => {$(
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct $name { $($field: $type),* }
        $(impl Call for $name {
            const REQUEST: u64 = request::<Self>($direction, $kind, $number);
        })?
    )*};
}

// What `kgsl` takes.
structures! {
    Property = 3 9 0x02 { kind: u32, to: u64, size: u64 }
    WaitTimestamp = 1 9 0x07 { context: u32, timestamp: u32, milliseconds: u32 }
    NewContext = 3 9 0x13 { flags: u32, id: u32 }
    CloseContext = 1 9 0x14 { id: u32 }
    ReadTimestamp = 3 9 0x16 { context: u32, kind: u32, timestamp: u32 }
    TimestampEvent = 3 9 0x33 { kind: u32, timestamp: u32, context: u32, to: u64, size: u64 }
    Allocate = 3 9 0x34 {
        id: u32, flags: u32, size: u64, mapped_size: u64, address: u64, unused: [u64; 2],
    }
    Free = 1 9 0x46 { flags: u64, event: u64, id: u32, kind: u32, size: u32 }
    Info = 3 9 0x47 {
        address: u64, flags: u64, size: u64, mapped_size: u64, mapped: u64, id: u32,
    }
    Import = 3 9 0x48 { from: u64, from_size: u64, flags: u64, kind: u32, id: u32 }
    Run = 3 9 0x4a {
        flags: u64,
        commands: u64, command_size: u32, command_count: u32,
        objects: u64, object_size: u32, object_count: u32,
        syncs: u64, sync_size: u32, sync_count: u32,
        context: u32, timestamp: u32,
    }
    Command { offset: u64, address: u64, size: u64, flags: u32, id: u32 }
    SyncPoint { what: u64, size: u64, kind: u32 }
    Submitted { context: u32, timestamp: u32 }
    Device {
        id: u32, chip: u32, mmu: u32, gmem_address: u64, gpu: u32, gmem_size: u64,
    }
    AllocateHeap = 3 b'H' 0 { size: u64, file: u32, file_flags: u32, heap_flags: u64 }
    AllocateIon = 3 b'I' 0 { size: u64, heaps: u32, flags: u32, file: u32, unused: u32 }
    IonHeaps = 3 b'I' 8 { count: u32, unused: u32, to: u64, unused2: [u32; 2] }
    IonHeap { name: [u8; 32], kind: u32, id: u32, unused: [u32; 3] }
    ExportFence = 3 b'b' 2 { flags: u32, file: i32 }
    ImportFence = 1 b'b' 3 { flags: u32, file: i32 }
    Poll { file: i32, events: u32 }
}

// What the guest gives.
structures! {
    Version {
        numbers: [u32; 3], name_size: u64, name: u64, date_size: u64, date: u64,
        description_size: u64, description: u64,
    }
    Capability { which: u64, value: u64 }
    Prime { handle: u32, flags: u32, file: i32 }
    Param { pipe: u32, which: u32, value: u64 }
    NewBuffer { size: u64, flags: u32, handle: u32 }
    BufferInfo { handle: u32, which: u32, value: u64, size: u32 }
    PrepareBuffer { handle: u32, how: u32, deadline: [u64; 2] }
    Advice { handle: u32, advice: u32, retained: u32 }
    Submit {
        flags: u32, fence: u32, buffer_count: u32, command_count: u32,
        buffers: u64, commands: u64,
        file: i32, queue: u32,
        in_syncs: u64, out_syncs: u64, in_count: u32, out_count: u32, sync_size: u32,
    }
    SubmitBuffer { flags: u32, handle: u32, address: u64 }
    SubmitCommand {
        kind: u32, buffer: u32, offset: u32, size: u32, unused: u32, relocations: u32, at: u64,
    }
    SubmitSync { handle: u32, flags: u32, point: u64 }
    WaitFence { fence: u32, flags: u32, deadline: [u64; 2], queue: u32 }
    NewQueue { flags: u32, priority: u32, id: u32 }
    QueryQueue { to: u64, id: u32, which: u32, size: u32 }
    NewSync { handle: u32, flags: u32 }
    SyncFile { handle: u32, flags: u32, file: i32 }
    WaitSyncs { handles: u64, deadline: i64, count: u32, flags: u32, first: u32 }
    Syncs { handles: u64, count: u32 }
}

const CONTEXT_FLAGS: u32 = 0x13; // SAVE_GMEM | NO_GMEM_ALLOC | PREAMBLE
const RUN_LIST: u64 = 4;
const COMMAND_IB: u32 = 1;
const EVENT_FENCE: u32 = 2;
const RETIRED: u32 = 2;
const FREE_ON_EVENT: u64 = 1;
const EVENT_TIMESTAMP: u32 = 1;
const SYNC_TIMESTAMP: u32 = 0;
const SYNC_FENCE: u32 = 1;
/// Most that `kgsl` takes for one submit.
const MAX_SYNCS: usize = 32;
const MEMORY_READ_ONLY: u32 = 1 << 24;
const MEMORY_WRITE_BACK: u32 = 3 << 26;
const MEMORY_COHERENT: u32 = 1 << 31;
const MEMORY_DMA_BUF: u32 = 3;

const BUFFER_SCANOUT: u32 = 1;
const BUFFER_READ_ONLY: u32 = 2;
const BUFFER_CACHED: u32 = 0x1_0000;
const BUFFER_CACHED_COHERENT: u32 = 0x8_0000;
/// What a submit does with a buffer, `msm` and dma-bufs have the same numbers for it.
const USE_READ: u32 = 1;
const USE_WRITE: u32 = 2;
const SUBMIT_FILE_IN: u32 = 0x4000_0000;
const SUBMIT_FILE_OUT: u32 = 0x2000_0000;
const SUBMIT_NO_IMPLICIT: u32 = 0x8000_0000;
const SUBMIT_BUFFER_NO_IMPLICIT: u32 = 8;
const SYNC_RESET: u32 = 1;
const WAIT_ALL: u32 = 1;
const QUEUE_PREEMPT: u32 = 1;

/// Smaller ones aren't pictures.
const SMALLEST_SHARED: u64 = 16384;
/// `select` can't have files from here on anyway.
const FIRST_FILE: u64 = 1024;

/// An empty packet.
const NOP: u32 = 0x7010_8000;

/// What a syncobj stands for is in the upper byte of its entry, the rest is a file, or a context
/// (24 bits) with its timestamp (32 bits).
const UNUSED: u64 = 0;
const UNSET: u64 = 1 << 56;
const DONE: u64 = 2 << 56;
const FILE: u64 = 3 << 56;
const SUBMITTED: u64 = 4 << 56;
const KIND: u64 = 0xff << 56;

/// Their index is the handle.
static SYNCS: [AtomicU64; 65536] = [const { AtomicU64::new(UNUSED) }; 65536];
/// Where to look for an unused one.
static NEXT_SYNC: AtomicU32 = AtomicU32::new(1);

/// The dma-buf that is the memory of a buffer.
struct Memory {
    /// 0 for none.
    file: AtomicU32,
    /// Other processes have it too.
    shared: AtomicBool,
    /// Which [`Gpu::file`] has it.
    gpu: AtomicU32,
    inode: AtomicU64,
}

/// Their index is the handle.
static MEMORIES: [Memory; 65536] = [const {
    Memory {
        file: AtomicU32::new(0),
        shared: AtomicBool::new(false),
        gpu: AtomicU32::new(0),
        inode: AtomicU64::new(0),
    }
}; 65536];
/// The highest handle there was.
static LAST_MEMORY: AtomicU32 = AtomicU32::new(0);

/// The last submit, as in [`SYNCS`].
static LAST: AtomicU64 = AtomicU64::new(DONE);

/// The dma-buf of a buffer.
fn memory(handle: u32) -> Option<(u64, &'static Memory)> {
    let memory = MEMORIES.get(handle as usize)?;
    let file = memory.file.load(SeqCst);
    (file != 0).then_some((file.into(), memory))
}

fn submitted(value: u64) -> Submitted {
    Submitted {
        context: (value >> 32) as u32 & 0xff_ffff,
        timestamp: value as u32,
    }
}

fn check(result: u64) -> Result<u64> {
    if failed(result) {
        Err(result as i64)
    } else {
        Ok(result)
    }
}

unsafe fn call<T: Call>(file: u64, what: &mut T) -> Result {
    loop {
        match check(syscall(
            IOCTL,
            file,
            T::REQUEST,
            addr_of_mut!(*what) as u64,
            0,
            0,
            0,
        )) {
            Err(EINTR) => {}
            result => return result.map(|_| ()),
        }
    }
}

unsafe fn close(file: u64) {
    syscall(CLOSE, file, 0, 0, 0, 0, 0);
}

unsafe fn duplicate(file: u64) -> Result<u64> {
    check(syscall(FCNTL, file, F_DUPFD_CLOEXEC, 0, 0, 0, 0))
}

unsafe fn read<T>(from: u64, index: u32) -> Result<T> {
    let mut value: T = zeroed();
    let size = size_of::<T>();
    match copy(
        addr_of_mut!(value).cast(),
        from + index as u64 * size as u64,
        size,
    ) {
        0 => Ok(value),
        _ => Err(EFAULT),
    }
}

unsafe fn now() -> u64 {
    let mut time = [0u64; 2];
    syscall(CLOCK_GETTIME, 1, time.as_mut_ptr() as u64, 0, 0, 0, 0);
    nanoseconds(time)
}

fn nanoseconds(time: [u64; 2]) -> u64 {
    time[0]
        .saturating_mul(1_000_000_000)
        .saturating_add(time[1])
}

/// A copy of `file` that is out of the way of what the guest opens. That needs a higher limit than
/// a login sets.
unsafe fn move_away(file: u64) -> Result<u64> {
    let copy = || check(syscall(FCNTL, file, F_DUPFD_CLOEXEC, FIRST_FILE, 0, 0, 0));
    copy().or_else(|_| {
        // How many files may be open: what is set, and the most that can be.
        let mut limit = [0u64; 2];
        let to = limit.as_mut_ptr() as u64;
        check(syscall(PRLIMIT64, 0, RLIMIT_NOFILE, 0, to, 0, 0))?;
        let limit = [limit[1]; 2];
        let from = limit.as_ptr() as u64;
        check(syscall(PRLIMIT64, 0, RLIMIT_NOFILE, from, 0, 0, 0))?;
        copy()
    })
}

/// Whether `file` is ready within `time`.
unsafe fn poll(file: u64, events: u32, time: u64) -> Result<bool> {
    let mut poll = Poll {
        file: file as i32,
        events,
    };
    let time = [0, time];
    let (poll, time) = (addr_of_mut!(poll) as u64, time.as_ptr() as u64);
    match check(syscall(PPOLL, poll, 1, time, 0, 0, 0)) {
        Err(EINTR) => Ok(false),
        ready => ready.map(|ready| ready != 0),
    }
}

/// `mmap` of the buffer at `offset`, if there is one.
pub unsafe fn map(at: u64, size: u64, access: u64, flags: u64, offset: u64) -> Option<i64> {
    let handle = u32::try_from((offset ^ SHARED_MEMORY) >> 12).ok()?;
    let (file, _) = memory(handle)?;
    Some(syscall(MMAP, at, size, access, flags, file, 0) as i64)
}

/// The DRM ioctl `request` for the GPU opened as `file`. `room` has space for [`AREA`] / 2 bytes.
pub unsafe fn answer(
    file: u64,
    request: u64,
    arg: u64,
    thread: &Thread,
    room: u64,
    chip: u32,
) -> i64 {
    let mut data = [0u64; 16];
    let (at, size) = (data.as_mut_ptr(), (request >> 16 & 0x3fff) as usize);
    if size > size_of_val(&data) {
        return EINVAL;
    }
    if copy(at.cast(), arg, size) != 0 {
        return EFAULT;
    }
    let gpu = Gpu {
        file,
        thread,
        room,
        chip,
    };
    let result = match request as u8 {
        0x00 => version(&mut *at.cast()),
        0x09 => gpu.close_buffer(*at as u32),
        0x0c => {
            let it = &mut *at.cast::<Capability>();
            it.value = match it.which {
                0x05 => 3, // PRIME: import and export
                0x13 => 1, // SYNCOBJ
                _ => 0,
            };
            Ok(())
        }
        0x2d => gpu.export_buffer(&mut *at.cast()),
        0x2e => gpu.import_buffer(&mut *at.cast()),
        0x40 => gpu.param(&mut *at.cast()),
        // Names for debugging are fine, address spaces of its own aren't.
        0x41 if (*at.cast::<Param>()).which != 0x16 => Ok(()),
        0x42 => gpu.new_buffer(&mut *at.cast()),
        0x43 => gpu.buffer_info(&mut *at.cast()),
        0x44 => gpu.prepare_buffer(&*at.cast()),
        0x45 => Ok(()),
        0x46 => gpu.submit(&mut *at.cast()),
        0x47 => {
            let it = &*at.cast::<WaitFence>();
            let submit = Submitted {
                context: it.queue,
                timestamp: it.fence,
            };
            gpu.wait(nanoseconds(it.deadline), ETIMEDOUT, |time| {
                gpu.retired(submit, time)
            })
        }
        0x48 => {
            (*at.cast::<Advice>()).retained = 1;
            Ok(())
        }
        0x4a => {
            let it = &mut *at.cast::<NewQueue>();
            if it.flags & !QUEUE_PREEMPT == 0 {
                gpu.new_context().map(|id| it.id = id)
            } else {
                Err(EINVAL)
            }
        }
        0x4b => call(file, &mut CloseContext { id: *at as u32 }),
        0x4c => gpu.query_queue(&*at.cast()),
        0xbf => {
            let it = &mut *at.cast::<NewSync>();
            new_sync(if it.flags & 1 != 0 { DONE } else { UNSET }).map(|handle| it.handle = handle)
        }
        0xc0 => set_sync(*at as u32, UNUSED),
        0xc1 => gpu.export_sync(&mut *at.cast()),
        0xc2 => {
            let it = &*at.cast::<SyncFile>();
            if it.flags & 1 != 0 {
                duplicate(it.file as u64).and_then(|file| set_sync(it.handle, FILE | file))
            } else {
                Err(EINVAL)
            }
        }
        0xc3 => gpu.wait_syncs(&mut *at.cast()),
        0xc4 => set_syncs(&*at.cast(), UNSET),
        0xc5 => set_syncs(&*at.cast(), DONE),
        _ => Err(EINVAL),
    };
    match result {
        Ok(()) if request >> 31 & 1 != 0 && copy(arg as *mut u8, at as u64, size) != 0 => EFAULT,
        Ok(()) => 0,
        Err(error) => error,
    }
}

unsafe fn version(it: &mut Version) -> Result {
    let _ = heap();
    const NAME: &[u8] = b"msm";
    // The first with buffers that are cached and coherent, the last without address spaces.
    it.numbers = [1, 8, 0];
    let size = NAME.len().min(it.name_size as usize);
    if size > 0 && copy(it.name as *mut u8, NAME.as_ptr() as u64, size) != 0 {
        return Err(EFAULT);
    }
    it.name_size = NAME.len() as u64;
    it.date_size = 0;
    it.description_size = 0;
    Ok(())
}

fn sync(handle: u32) -> Result<&'static AtomicU64> {
    let sync = SYNCS.get(handle as usize).ok_or(ENOENT)?;
    if sync.load(SeqCst) == UNUSED {
        return Err(ENOENT);
    }
    Ok(sync)
}

fn new_sync(value: u64) -> Result<u32> {
    for _ in 0..SYNCS.len() {
        let handle = NEXT_SYNC.fetch_add(1, SeqCst) % SYNCS.len() as u32;
        let sync = &SYNCS[handle as usize];
        if handle != 0 && sync.compare_exchange(UNUSED, value, SeqCst, SeqCst).is_ok() {
            return Ok(handle);
        }
    }
    Err(EMFILE)
}

unsafe fn set_sync(handle: u32, value: u64) -> Result {
    let sync = sync(handle)?;
    let old = sync.swap(value, SeqCst);
    match old & KIND {
        FILE => close(old & !KIND),
        UNSET => {
            let word = sync.as_ptr() as u64 + 4;
            syscall(FUTEX, word, FUTEX_WAKE_PRIVATE, i32::MAX as u64, 0, 0, 0);
        }
        _ => {}
    }
    Ok(())
}

unsafe fn set_syncs(it: &Syncs, value: u64) -> Result {
    for i in 0..it.count {
        set_sync(read(it.handles, i)?, value)?;
    }
    Ok(())
}

struct Gpu<'a> {
    file: u64,
    thread: &'a Thread,
    room: u64,
    /// See [`super::shared::Shared::gpu_chip`].
    chip: u32,
}

impl Gpu<'_> {
    unsafe fn call<T: Call>(&self, what: &mut T) -> Result {
        call(self.file, what)
    }

    unsafe fn property<T>(&self, kind: u32) -> Result<T> {
        let mut value: T = zeroed();
        let (to, size) = (addr_of_mut!(value) as u64, size_of::<T>() as u64);
        self.call(&mut Property { kind, to, size })?;
        Ok(value)
    }

    unsafe fn param(&self, it: &mut Param) -> Result {
        const FOUR_CHANNELS: u64 = 0;
        const EIGHT_CHANNELS: u64 = 1;
        let device: Device = self.property(1)?;
        let [_, patch, minor, major] = device.chip.to_le_bytes().map(u64::from);
        let model = major * 100 + minor * 10 + patch;
        it.value = match it.which {
            0x01 => model,
            0x02 => device.gmem_size,
            0x03 if self.chip != 0 => self.chip.into(),
            0x03 => device.chip.into(),
            0x06 => self.property(0x13)?,
            // How many priorities, faults and suspends there are.
            0x07 => 1,
            0x09 | 0x0a => 0,
            0x10 => self.property::<u32>(0x17)?.into(),
            0x11 => self.property::<u32>(0x2d)?.into(),
            // As the driver for `kgsl` in Mesa has it.
            0x12 => match self.property::<u32>(0x1b)? {
                _ if model == 663 => 4,
                1 => 7,
                _ => 6,
            },
            0x13 => match self.property::<u32>(0x1b)? {
                _ if matches!(model, 635 | 663 | 680) => EIGHT_CHANNELS,
                1..=3 => FOUR_CHANNELS,
                _ => EIGHT_CHANNELS,
            },
            0x14 => self.property(0x2f)?,
            _ => return Err(EINVAL),
        };
        Ok(())
    }

    unsafe fn info(&self, id: u32) -> Result<Info> {
        let mut info = Info { id, ..zeroed() };
        self.call(&mut info)?;
        Ok(info)
    }

    unsafe fn new_buffer(&self, it: &mut NewBuffer) -> Result {
        it.handle = self.allocate(it.size, it.flags)?;
        // Some of what the GPU does only looks at the lower half of an address.
        let start = self.info(it.handle)?.address;
        if (start ^ (start + it.size - 1)) >> 32 != 0 {
            let other = self.allocate(it.size, it.flags);
            self.close_buffer(it.handle)?;
            it.handle = other?;
        }
        Ok(())
    }

    unsafe fn allocate(&self, size: u64, kind: u32) -> Result<u32> {
        // Mesa doesn't tell which ones it is going to share, only which ones it isn't.
        let private = kind & (BUFFER_CACHED | BUFFER_CACHED_COHERENT | BUFFER_READ_ONLY) != 0;
        let scanout = kind & BUFFER_SCANOUT != 0;
        if scanout || !private && size >= SMALLEST_SHARED {
            let result = self.allocate_shared(size);
            if scanout || result.is_ok() {
                return result;
            }
        }
        let mut flags = 0;
        if kind & (BUFFER_CACHED | BUFFER_CACHED_COHERENT) != 0 {
            flags |= MEMORY_WRITE_BACK;
        }
        if kind & BUFFER_CACHED_COHERENT != 0 {
            flags |= MEMORY_COHERENT;
        }
        if kind & BUFFER_READ_ONLY != 0 {
            flags |= MEMORY_READ_ONLY;
        }
        let mut memory = Allocate {
            flags,
            size,
            ..zeroed()
        };
        self.call(&mut memory)?;
        // Older ones ignore what they don't have.
        if memory.flags & flags != flags {
            self.close_buffer(memory.id)?;
            return Err(EINVAL);
        }
        Ok(memory.id)
    }

    unsafe fn allocate_shared(&self, size: u64) -> Result<u32> {
        let heap = heap()?;
        let mut memory = AllocateHeap {
            size,
            file_flags: O_RDWR_CLOEXEC,
            ..zeroed()
        };
        let is_cached = call(heap, &mut memory).is_ok();
        let file = if is_cached {
            memory.file.into()
        } else {
            allocate_ion(heap, size)?
        };
        let result = self.take(file);
        close(file);
        let handle = result?;
        // The GPU has to know if it is cached.
        if is_cached && self.info(handle)?.flags & u64::from(MEMORY_COHERENT) == 0 {
            self.close_buffer(handle)?;
            return Err(EINVAL);
        }
        Ok(handle)
    }

    /// The handle of a new buffer with the dma-buf `file` for its memory.
    unsafe fn take(&self, file: u64) -> Result<u32> {
        let inode = inode(file)?;
        let file = move_away(file)?;
        let from = file as i32;
        let mut import = Import {
            from: addr_of!(from) as u64,
            from_size: 4,
            flags: 0,
            kind: MEMORY_DMA_BUF,
            id: 0,
        };
        if let Err(error) = self.call(&mut import) {
            close(file);
            return Err(error);
        }
        let Some(memory) = MEMORIES.get(import.id as usize) else {
            close(file);
            self.close_buffer(import.id)?;
            return Err(EMFILE);
        };
        memory.gpu.store(self.file as u32, SeqCst);
        memory.inode.store(inode, SeqCst);
        memory.file.store(file as u32, SeqCst);
        LAST_MEMORY.fetch_max(import.id, SeqCst);
        Ok(import.id)
    }

    unsafe fn import_buffer(&self, it: &mut Prime) -> Result {
        let inode = inode(it.file as u64)?;
        let known = MEMORIES[..=LAST_MEMORY.load(SeqCst) as usize]
            .iter()
            .position(|known| {
                inode != 0
                    && known.inode.load(SeqCst) == inode
                    && known.gpu.load(SeqCst) == self.file as u32
            });
        it.handle = match known {
            Some(handle) => handle as u32,
            None => self.take(it.file as u64)?,
        };
        MEMORIES[it.handle as usize].shared.store(true, SeqCst);
        Ok(())
    }

    unsafe fn export_buffer(&self, it: &mut Prime) -> Result {
        let (file, memory) = memory(it.handle).ok_or(EINVAL)?;
        let last = LAST.load(SeqCst);
        if !memory.shared.swap(true, SeqCst) && last != DONE {
            self.tell(file, USE_WRITE, submitted(last))?;
        }
        it.file = duplicate(file)? as i32;
        Ok(())
    }

    unsafe fn close_buffer(&self, handle: u32) -> Result {
        if let Some((file, memory)) = memory(handle) {
            memory.inode.store(0, SeqCst);
            memory.shared.store(false, SeqCst);
            memory.file.store(0, SeqCst);
            close(file);
        }
        // The GPU may still use it.
        let last = LAST.load(SeqCst);
        if last != DONE && self.free_after(handle, submitted(last)).is_ok() {
            return Ok(());
        }
        self.call(&mut Free {
            id: handle,
            ..zeroed()
        })
    }

    unsafe fn free_after(&self, id: u32, mut submit: Submitted) -> Result {
        self.call(&mut Free {
            flags: FREE_ON_EVENT,
            event: addr_of_mut!(submit) as u64,
            id,
            kind: EVENT_TIMESTAMP,
            size: size_of::<Submitted>() as u32,
        })
    }

    unsafe fn buffer_info(&self, it: &mut BufferInfo) -> Result {
        match it.which {
            0 => {
                let shared = if memory(it.handle).is_some() {
                    SHARED_MEMORY
                } else {
                    0
                };
                it.value = shared | (it.handle as u64) << 12;
            }
            1 => it.value = self.info(it.handle)?.address,
            // A name for debugging, and what a driver wants to tell others about it.
            2 | 6 => {}
            7 => it.size = 0,
            _ => return Err(EINVAL),
        };
        Ok(())
    }

    /// Mesa knows itself when its own buffers are idle.
    unsafe fn prepare_buffer(&self, it: &PrepareBuffer) -> Result {
        const NO_WAIT: u32 = 4;
        const EBUSY: i64 = -16;
        let Some((file, _)) = memory(it.handle).filter(|(_, it)| it.shared.load(SeqCst)) else {
            return Ok(());
        };
        // To write, everybody has to be done, to read only who writes.
        let events = if it.how & USE_WRITE != 0 {
            POLLOUT
        } else {
            POLLIN
        };
        if it.how & NO_WAIT != 0 {
            return poll(file, events, 0)?.then_some(()).ok_or(EBUSY);
        }
        self.wait(nanoseconds(it.deadline), ETIMEDOUT, |time| {
            poll(file, events, time)
        })
    }

    /// Tells who uses the dma-buf `file` next what `submit` does with it (`USE_`), or waits for
    /// that where it isn't possible.
    unsafe fn tell(&self, file: u64, flags: u32, submit: Submitted) -> Result {
        let fence = self.fence(submit)?;
        let told = call(
            file,
            &mut ImportFence {
                flags,
                file: fence as i32,
            },
        );
        close(fence);
        while told.is_err() && !self.retired(submit, SLICE)? {}
        Ok(())
    }

    unsafe fn new_context(&self) -> Result<u32> {
        let mut context = NewContext {
            flags: CONTEXT_FLAGS,
            id: 0,
        };
        self.call(&mut context)?;
        Ok(context.id)
    }

    /// How often work of a queue was lost.
    unsafe fn query_queue(&self, it: &QueryQueue) -> Result {
        if it.which != 0 {
            return Err(EINVAL);
        }
        // Forgets it when asked, so it isn't a count.
        let mut state = it.id;
        let (to, size) = (addr_of_mut!(state) as u64, 4);
        self.call(&mut Property { kind: 9, to, size })?;
        let lost = u64::from(state != 0);
        match copy(
            it.to as *mut u8,
            addr_of!(lost) as u64,
            it.size.min(8) as usize,
        ) {
            0 => Ok(()),
            _ => Err(EFAULT),
        }
    }

    /// Tries `done`, which may block for the time it gets, until `deadline`. `late` is the error
    /// after that. The guest tries again when a signal is waiting.
    unsafe fn wait(
        &self,
        deadline: u64,
        late: i64,
        mut done: impl FnMut(u64) -> Result<bool>,
    ) -> Result {
        loop {
            let left = deadline.saturating_sub(now());
            if done(left.min(SLICE))? {
                return Ok(());
            }
            if left == 0 {
                return Err(late);
            }
            if read_volatile(addr_of!(self.thread.signals)) != 0 {
                return Err(EINTR);
            }
        }
    }

    /// Whether the GPU is done with a submit within `time`.
    unsafe fn retired(&self, submit: Submitted, time: u64) -> Result<bool> {
        let Submitted { context, timestamp } = submit;
        let mut last = ReadTimestamp {
            context,
            kind: RETIRED,
            timestamp: 0,
        };
        self.call(&mut last)?;
        if last.timestamp.wrapping_sub(timestamp) as i32 >= 0 {
            return Ok(true);
        }
        if time == 0 {
            return Ok(false);
        }
        let milliseconds = time.div_ceil(1_000_000) as u32;
        match self.call(&mut WaitTimestamp {
            context,
            timestamp,
            milliseconds,
        }) {
            Ok(()) => Ok(true),
            Err(ETIMEDOUT) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// A file that is ready when the GPU is done with a submit.
    unsafe fn fence(&self, submit: Submitted) -> Result<u64> {
        let mut file = -1i32;
        self.call(&mut TimestampEvent {
            kind: EVENT_FENCE,
            timestamp: submit.timestamp,
            context: submit.context,
            to: addr_of_mut!(file) as u64,
            size: 4,
        })?;
        const F_SETFD: u64 = 2;
        syscall(FCNTL, file as u64, F_SETFD, 1, 0, 0, 0);
        Ok(file as u64)
    }

    unsafe fn export_sync(&self, it: &mut SyncFile) -> Result {
        if it.flags & 1 == 0 {
            return Err(EINVAL);
        }
        let value = sync(it.handle)?.load(SeqCst);
        let file = match value & KIND {
            FILE => duplicate(value & !KIND)?,
            SUBMITTED => self.fence(submitted(value))?,
            DONE => {
                // Nothing was ever submitted to it.
                let context = self.new_context()?;
                let file = self.fence(Submitted {
                    context,
                    timestamp: 0,
                });
                self.call(&mut CloseContext { id: context })?;
                file?
            }
            _ => return Err(EINVAL),
        };
        it.file = file as i32;
        Ok(())
    }

    /// Whether a syncobj is signaled within `time`.
    unsafe fn signaled(&self, handle: u32, time: u64) -> Result<bool> {
        let sync = sync(handle)?;
        let value = sync.load(SeqCst);
        match value & KIND {
            DONE => Ok(true),
            FILE => poll(value & !KIND, POLLIN, time),
            SUBMITTED => self.retired(submitted(value), time),
            _ => {
                if time != 0 {
                    let (word, time) = (sync.as_ptr() as u64 + 4, [0, time]);
                    let time = time.as_ptr() as u64;
                    syscall(FUTEX, word, FUTEX_WAIT_PRIVATE, value >> 32, time, 0, 0);
                }
                Ok(false)
            }
        }
    }

    unsafe fn wait_syncs(&self, it: &mut WaitSyncs) -> Result {
        let WaitSyncs { handles, count, .. } = *it;
        let deadline = it.deadline.max(0) as u64;
        let mut at = 0;
        if it.flags & WAIT_ALL != 0 {
            return self.wait(deadline, ETIME, |time| {
                while at < count && self.signaled(read(handles, at)?, time)? {
                    at += 1;
                }
                Ok(at == count)
            });
        }
        let first = &mut it.first;
        self.wait(deadline, ETIME, |time| {
            for i in 0..count {
                // Only the last one is waited for, but not long.
                let time = match (count, i + 1 == count) {
                    (1, _) => time,
                    (_, true) => time.min(1_000_000),
                    _ => 0,
                };
                if self.signaled(read(handles, i)?, time)? {
                    *first = i;
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    unsafe fn submit(&self, it: &mut Submit) -> Result {
        let mut points: [SyncPoint; MAX_SYNCS] = zeroed();
        let mut syncs = Waits {
            points: &mut points,
            values: [0; MAX_SYNCS],
            count: 0,
            files: 0,
        };
        let result = self.submit_after(it, &mut syncs);
        for i in 0..syncs.count {
            if syncs.files >> i & 1 != 0 {
                close(syncs.values[i] & 0xffff_ffff);
            }
        }
        let submit = result?;
        it.fence = submit.timestamp;
        let value = SUBMITTED | (submit.context as u64) << 32 | submit.timestamp as u64;
        LAST.store(value, SeqCst);
        for i in 0..it.in_count {
            let sync: SubmitSync = read(it.in_syncs, i)?;
            if sync.flags & SYNC_RESET != 0 {
                set_sync(sync.handle, UNSET)?;
            }
        }
        for i in 0..it.out_count {
            set_sync(read::<SubmitSync>(it.out_syncs, i)?.handle, value)?;
        }
        if it.flags & SUBMIT_FILE_OUT != 0 {
            it.file = self.fence(submit)? as i32;
        }
        // Also when the guest said not to wait for the others: they may still wait for it.
        self.each_shared(it, |file, flags| match flags & (USE_READ | USE_WRITE) {
            0 => Ok(()),
            flags => self.tell(file, flags, submit),
        })
    }

    /// The buffers of a submit that others have too, with what it does to them (`USE_`).
    unsafe fn each_shared(&self, it: &Submit, mut each: impl FnMut(u64, u32) -> Result) -> Result {
        for i in 0..it.buffer_count {
            let buffer: SubmitBuffer = read(it.buffers, i)?;
            match memory(buffer.handle) {
                Some((file, memory)) if memory.shared.load(SeqCst) => each(file, buffer.flags)?,
                _ => {}
            }
        }
        Ok(())
    }

    /// Gives the GPU the commands of `it`, to run after `waits`.
    unsafe fn submit_after(&self, it: &Submit, waits: &mut Waits) -> Result<Submitted> {
        if it.flags & SUBMIT_FILE_IN != 0 {
            waits.add(self, FILE | it.file as u32 as u64, false)?;
        }
        for i in 0..it.in_count {
            let value = sync(read::<SubmitSync>(it.in_syncs, i)?.handle)?.load(SeqCst);
            match value & KIND {
                DONE => {}
                SUBMITTED if submitted(value).context == it.queue => {}
                UNSET => return Err(EINVAL),
                _ => waits.add(self, value, false)?,
            }
        }
        self.each_shared(it, |file, flags| {
            if (it.flags & SUBMIT_NO_IMPLICIT) | (flags & SUBMIT_BUFFER_NO_IMPLICIT) != 0 {
                return Ok(());
            }
            let flags = flags & (USE_READ | USE_WRITE);
            let mut fence = ExportFence { flags, file: -1 };
            match call(file, &mut fence) {
                Ok(()) => waits.add(self, FILE | fence.file as u32 as u64, true),
                // Then nobody could tell.
                Err(_) => Ok(()),
            }
        })?;

        let count = it.command_count.max(1) as usize;
        let size = count * size_of::<Command>();
        let mut commands = self.room;
        if size as u64 > AREA / 2 {
            let flags = MAP_PRIVATE_ANONYMOUS;
            commands = check(syscall(
                MMAP,
                0,
                size as u64,
                PROT_READ_WRITE,
                flags,
                u64::MAX,
                0,
            ))?;
        }
        let result = self.run(it, commands, waits);
        if commands != self.room {
            syscall(MUNMAP, commands, size as u64, 0, 0, 0, 0);
        }
        result
    }

    unsafe fn run(&self, it: &Submit, commands: u64, waits: &Waits) -> Result<Submitted> {
        let mut run = Run {
            flags: RUN_LIST,
            commands,
            command_size: size_of::<Command>() as u32,
            command_count: it.command_count,
            syncs: waits.points.as_ptr() as u64,
            sync_size: size_of::<SyncPoint>() as u32,
            sync_count: waits.count as u32,
            context: it.queue,
            ..zeroed()
        };
        let command = commands as *mut Command;
        for i in 0..it.command_count {
            let from: SubmitCommand = read(it.commands, i)?;
            if from.relocations != 0 || from.buffer >= it.buffer_count {
                return Err(EINVAL);
            }
            let buffer: SubmitBuffer = read(it.buffers, from.buffer)?;
            let start = match buffer.address {
                0 => self.info(buffer.handle)?.address,
                address => address,
            };
            *command.add(i as usize) = Command {
                offset: 0,
                address: start + from.offset as u64,
                size: from.size.into(),
                flags: COMMAND_IB,
                id: buffer.handle,
            };
        }
        if it.command_count > 0 {
            self.call(&mut run)?;
        } else {
            // Without any command, `kgsl` would never finish it.
            let mut memory = Allocate {
                size: 4096,
                ..zeroed()
            };
            self.call(&mut memory)?;
            let offset = (memory.id as u64) << 12;
            let nop = syscall(
                MMAP,
                0,
                4096,
                PROT_READ_WRITE,
                MAP_SHARED,
                self.file,
                offset,
            );
            let result = check(nop).and_then(|nop| {
                *(nop as *mut u32) = NOP;
                syscall(MUNMAP, nop, 4096, 0, 0, 0, 0);
                *command = Command {
                    offset: 0,
                    address: memory.address,
                    size: 4,
                    flags: COMMAND_IB,
                    id: memory.id,
                };
                run.command_count = 1;
                self.call(&mut run)
            });
            let submit = Submitted {
                context: it.queue,
                timestamp: run.timestamp,
            };
            match result {
                Ok(()) => self.free_after(memory.id, submit)?,
                Err(_) => self.close_buffer(memory.id)?,
            }
            result?;
        }
        Ok(Submitted {
            context: it.queue,
            timestamp: run.timestamp,
        })
    }
}

/// What a submit has to wait for.
struct Waits<'a> {
    points: &'a mut [SyncPoint; MAX_SYNCS],
    /// What they point to.
    values: [u64; MAX_SYNCS],
    count: usize,
    /// Which of them are files to close.
    files: u32,
}

impl Waits<'_> {
    /// `value` as in [`SYNCS`].
    unsafe fn add(&mut self, gpu: &Gpu, value: u64, close_it: bool) -> Result {
        if self.count == MAX_SYNCS {
            // Waits here for what is too much.
            while !match value & KIND {
                FILE => poll(value & !KIND, POLLIN, SLICE)?,
                _ => gpu.retired(submitted(value), SLICE)?,
            } {}
            if close_it {
                close(value & !KIND);
            }
            return Ok(());
        }
        let i = self.count;
        let (kind, size) = if value & KIND == FILE {
            self.values[i] = value & !KIND;
            (SYNC_FENCE, 4)
        } else {
            let Submitted { context, timestamp } = submitted(value);
            self.values[i] = context as u64 | (timestamp as u64) << 32;
            (SYNC_TIMESTAMP, 8)
        };
        self.points[i] = SyncPoint {
            what: addr_of!(self.values[i]) as u64,
            size,
            kind,
        };
        self.files |= u32::from(close_it) << i;
        self.count += 1;
        Ok(())
    }
}

/// The number of a dma-buf, or 0 before Linux 5.3, where all have the same one, and no size.
unsafe fn inode(file: u64) -> Result<u64> {
    let mut about = [0u64; 16];
    check(syscall(FSTAT, file, about.as_mut_ptr() as u64, 0, 0, 0, 0))?;
    let [_, number, _, _, _, _, size, ..] = about;
    Ok(if size == 0 { 0 } else { number })
}

/// Where memory comes from. Open from the start: a sandbox may not allow it later.
unsafe fn heap() -> Result<u64> {
    static HEAP: AtomicU64 = AtomicU64::new(0);
    if HEAP.load(SeqCst) == 0 {
        let open =
            |path: &CStr| check(syscall(OPENAT, 0, path.as_ptr() as u64, O_CLOEXEC, 0, 0, 0));
        // The other one before Linux 5.10.
        let file = open(c"/dev/dma_heap/system").or_else(|_| open(c"/dev/ion"))?;
        let heap = move_away(file);
        close(file);
        HEAP.store(heap?, SeqCst);
    }
    Ok(HEAP.load(SeqCst))
}

unsafe fn allocate_ion(ion: u64, size: u64) -> Result<u64> {
    let mut heaps: [IonHeap; 16] = zeroed();
    let mut query = IonHeaps {
        count: heaps.len() as u32,
        to: heaps.as_mut_ptr() as u64,
        ..zeroed()
    };
    call(ion, &mut query)?;
    let system = heaps.iter().find(|it| it.name.starts_with(b"system\0"));
    let mut memory = AllocateIon {
        size,
        heaps: 1 << system.ok_or(EINVAL)?.id,
        ..zeroed()
    };
    call(ion, &mut memory)?;
    Ok(memory.file.into())
}
