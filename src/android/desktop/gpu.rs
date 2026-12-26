//! What Linux has to know about the phone's GPU.

use std::{
    ffi::{c_void, CStr},
    fs::File,
    io::{self, IoSlice, IoSliceMut},
    os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
    ptr::{from_mut, null_mut},
    slice::from_raw_parts,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex, OnceLock, PoisonError, Weak,
    },
};

use ndk_sys::{AHardwareBuffer, AHardwareBuffer_Desc};
use rustix::{
    mm::{mmap, munmap, MapFlags, ProtFlags},
    net::{
        recvmsg, sendmsg, socketpair, AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage,
        RecvFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketFlags, SocketType,
    },
};

use crate::android::utils::ndk::symbol;

/// The GPU of phones with a Qualcomm chip, the only one that PRoot translates to Linux `msm`.
pub const GPU: &str = "/dev/kgsl-3d0";
/// The GPU of phones with an Arm Mali `mali_kbase` kernel driver.
pub const MALI_GPU: &str = "/dev/mali0";

const GET_PROPERTY: u32 = 0xc018_0902;
const DEVICE_INFO: u64 = 1;
const NEW_MEMORY: u32 = 0xc030_0934;
const NEW_CONTEXT: u32 = 0xc008_0913;
const RUN: u32 = 0xc040_094a;
const WAIT: u32 = 0x400c_0907;
const ION_HEAP_QUERY: u32 = 0xc018_4908;
/// `_IOWR(0x80, 52, struct kbase_ioctl_version_check)` (`u16 major, u16 minor`).
const KBASE_VERSION_CHECK: u32 = 0xc004_8034;
/// `_IOWR('H', 0, struct dma_heap_allocation_data)`.
const DMA_HEAP_ALLOC: u32 = 0xc018_4800;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuKind {
    Adreno,
    Mali,
}

const ADRENO_740: u32 = 0x4305_0a01;
/// The same GPU for Mesa, except that it sets [`HINT`].
const ADRENO_740_WITH_HINT: u32 = 0x4305_0b00;

/// `TPL1_DBG_ECO_CNTL1`, a register, and its bit `TP_UBWC_FLAG_HINT`.
const REGISTER: u32 = 0xb602;
const HINT: u32 = 1 << 18;

extern "C" {
    fn ioctl(file: i32, request: i32, ...) -> i32;
}

pub(super) fn request(file: &impl AsRawFd, request: u32, argument: *mut c_void) -> bool {
    unsafe { ioctl(file.as_raw_fd(), request as i32, argument) == 0 }
}

fn open() -> io::Result<File> {
    File::options().read(true).write(true).open(GPU)
}

/// The number of its model.
fn chip() -> Option<u32> {
    static CHIP: OnceLock<Option<u32>> = OnceLock::new();
    *CHIP.get_or_init(|| {
        let mut about = [0u32; 10];
        let mut property = [DEVICE_INFO, from_mut(&mut about) as u64, 40];
        let known = request(&open().ok()?, GET_PROPERTY, property.as_mut_ptr().cast());
        known.then_some(about[1])
    })
}

/// The kbase uAPI `(major, minor)` version if `/dev/mali0` responds to `VERSION_CHECK`.
fn mali_version() -> Option<(u16, u16)> {
    static VERSION: OnceLock<Option<(u16, u16)>> = OnceLock::new();
    *VERSION.get_or_init(|| {
        let file = File::options().read(true).write(true).open(MALI_GPU).ok()?;
        let mut version = [0u16; 2];
        request(&file, KBASE_VERSION_CHECK, version.as_mut_ptr().cast())
            .then_some((version[0], version[1]))
    })
}

/// Which GPU driver Linux can use on this phone, if any.
pub fn gpu_kind() -> Option<GpuKind> {
    static KIND: OnceLock<Option<GpuKind>> = OnceLock::new();
    *KIND.get_or_init(|| {
        let dma_heap = File::open("/dev/dma_heap/system").is_ok();
        let shares = dma_heap
            || File::open("/dev/ion")
                .is_ok_and(|ion| request(&ion, ION_HEAP_QUERY, [0u64; 3].as_mut_ptr().cast()));
        let adreno = chip();
        let mali = mali_version();
        let kind = if adreno.is_some_and(|chip| chip >> 24 >= 6) && shares {
            Some(GpuKind::Adreno)
        } else if mali.is_some() && dma_heap {
            Some(GpuKind::Mali)
        } else {
            None
        };
        log::info!(
            "GPU {kind:?} (adreno={adreno:x?}, mali={mali:?}), shares memory: {shares} (dma_heap={dma_heap})"
        );
        kind
    })
}

/// Whether Linux can use the GPU.
pub fn has_gpu() -> bool {
    gpu_kind().is_some()
}

/// Whether this phone uses Qualcomm Adreno (`kgsl` translated to `msm` in PRoot).
pub fn is_adreno() -> bool {
    gpu_kind() == Some(GpuKind::Adreno)
}

/// Whether this phone uses Arm Mali (`mali_kbase` on `/dev/mali0`).
pub fn is_mali() -> bool {
    gpu_kind() == Some(GpuKind::Mali)
}

/// The host GPU device path for `zwp_linux_dmabuf_v1` device reporting.
pub fn gpu_device() -> Option<&'static str> {
    match gpu_kind()? {
        GpuKind::Adreno => Some(GPU),
        GpuKind::Mali => Some(MALI_GPU),
    }
}

#[repr(C)]
struct DmaHeapAlloc {
    len: u64,
    fd: u32,
    fd_flags: u32,
    heap_flags: u64,
}

/// Allocate a small `dma-buf` from `/dev/dma_heap/system` for startup zero-copy probing.
pub fn alloc_test_dmabuf(bytes: u64) -> Option<OwnedFd> {
    const O_RDWR_CLOEXEC: u32 = 0o2000002;
    let heap = File::open("/dev/dma_heap/system").ok()?;
    let mut alloc = DmaHeapAlloc {
        len: bytes,
        fd: 0,
        fd_flags: O_RDWR_CLOEXEC,
        heap_flags: 0,
    };
    if !request(&heap, DMA_HEAP_ALLOC, from_mut(&mut alloc).cast()) || (alloc.fd as i32) < 0 {
        return None;
    }
    Some(unsafe { OwnedFd::from_raw_fd(alloc.fd as i32) })
}

/// Log Android's `AHardwareBuffer` stride and `native_handle_t` counts for `size`.
pub fn probe_ahb_layout(size: (i32, i32)) {
    let Some(model) = Model::new(size) else {
        log::warn!("Mali probe: AHardwareBuffer_allocate({size:?}) failed");
        return;
    };
    unsafe {
        let handle_of: Option<extern "C" fn(*mut AHardwareBuffer) -> *const i32> =
            symbol(WINDOW, c"AHardwareBuffer_getNativeHandle");
        if let Some(handle_of) = handle_of {
            let h = handle_of(model.buffer);
            if !h.is_null() {
                let [version, num_fds, num_ints] = *h.cast::<[i32; 3]>();
                log::info!(
                    "Mali probe: AHB {size:?} -> stride={} px ({} bytes), native_handle version={version} numFds={num_fds} numInts={num_ints}",
                    model.stride,
                    model.stride * 4
                );
                return;
            }
        }
    }
    log::info!(
        "Mali probe: AHB {size:?} -> stride={} px (no native_handle)",
        model.stride
    );
}

static HAS_HINT: OnceLock<bool> = OnceLock::new();

/// The number to tell Mesa, if it isn't the real one.
pub fn chip_for_mesa() -> Option<u32> {
    (HAS_HINT.get() == Some(&true)).then_some(ADRENO_740_WITH_HINT)
}

/// On an Adreno 740, all drivers have to set [`HINT`], or none. Otherwise there are holes in
/// compressed pictures. Only some versions of Android's do, so look what it left behind after it
/// did what `draw` asks for. The GPU forgets it when it rests, which is quick.
pub fn look_for_hint(draw: impl Fn()) {
    if chip() == Some(ADRENO_740) && HAS_HINT.get().is_none() {
        let register = (0..20).find_map(|_| read_register(&draw).filter(|it| *it != 0));
        log::info!("GPU register: {register:x?}");
        let _ = HAS_HINT.set(register.is_some_and(|it| it & HINT != 0));
    }
}

fn read_register(draw: impl Fn()) -> Option<u32> {
    const SIZE: usize = 4096;
    const RESULT: usize = 512;
    let gpu = open().ok()?;
    let ask = |what, with: &mut [u64]| request(&gpu, what, with.as_mut_ptr().cast()).then_some(());
    let mut memory = [0, SIZE as u64, 0, 0, 0, 0];
    ask(NEW_MEMORY, &mut memory)?;
    let [id, _, _, address, ..] = memory.map(|it| it & 0xffff_ffff_ffff);
    let id = id & 0xffff_ffff;
    // Keeps its registers and the GPU's own memory to itself.
    let mut context = [0x13];
    ask(NEW_CONTEXT, &mut context)?;
    let access = ProtFlags::READ | ProtFlags::WRITE;
    let to = address + RESULT as u64 * 4;
    // CP_REG_TO_MEM
    let command = [0x703e_8003, REGISTER, to as u32, (to >> 32) as u32];
    let mut commands = [0, address, size_of_val(&command) as u64, 1 | id << 32];
    let list = from_mut(&mut commands) as u64;
    let mut run = [4, list, 32 | 1 << 32, 0, 0, 0, 0, context[0] >> 32];
    unsafe {
        let shared = mmap(null_mut(), SIZE, access, MapFlags::SHARED, &gpu, id << 12).ok()?;
        let words = shared.cast::<u32>();
        words.cast::<[u32; 4]>().write_volatile(command);
        draw();
        let ran = ask(RUN, &mut run).and_then(|()| ask(WAIT, &mut [run[7], 1000]));
        let value = words.add(RESULT).read_volatile();
        let _ = munmap(shared, SIZE);
        ran.map(|()| value)
    }
}

const WINDOW: &CStr = c"libnativewindow.so";

/// A buffer of Android's, whose rows are one after the other.
struct Model {
    buffer: *mut AHardwareBuffer,
    size: (i32, i32),
    /// Pixels from one row to the next.
    stride: i32,
}

unsafe impl Send for Model {}
unsafe impl Sync for Model {}

impl Model {
    /// The last one, if it has this size and something still needs it.
    fn of(size: (i32, i32)) -> Option<Arc<Self>> {
        static LAST: Mutex<Weak<Model>> = Mutex::new(Weak::new());
        let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        let model = last.upgrade().filter(|it| it.size == size);
        let model = model.or_else(|| Self::new(size).map(Arc::new))?;
        *last = Arc::downgrade(&model);
        Some(model)
    }

    fn new(size: (i32, i32)) -> Option<Self> {
        const RGBA: u32 = 1;
        /// The CPU often reads and writes it, and the GPU reads it.
        const USAGE: u64 = 0x133;
        let mut like = AHardwareBuffer_Desc {
            width: size.0 as u32,
            height: size.1 as u32,
            layers: 1,
            format: RGBA,
            usage: USAGE,
            stride: 0,
            rfu0: 0,
            rfu1: 0,
        };
        let mut buffer = null_mut();
        unsafe {
            let make: extern "C" fn(*const AHardwareBuffer_Desc, *mut *mut AHardwareBuffer) -> i32 =
                symbol(WINDOW, c"AHardwareBuffer_allocate")?;
            let describe: extern "C" fn(*mut AHardwareBuffer, *mut AHardwareBuffer_Desc) =
                symbol(WINDOW, c"AHardwareBuffer_describe")?;
            if make(&like, &mut buffer) != 0 {
                return None;
            }
            describe(buffer, &mut like);
        }
        Some(Self {
            buffer,
            size,
            stride: like.stride as i32,
        })
    }
}

impl Drop for Model {
    fn drop(&mut self) {
        unsafe {
            if let Some(free) = symbol(WINDOW, c"AHardwareBuffer_release") {
                let free: extern "C" fn(*mut AHardwareBuffer) = free;
                free(self.buffer);
            }
        }
    }
}

/// What Linux drew, as a buffer that Android's driver reads where it is.
#[repr(C)]
struct Shared {
    /// An `ANativeWindowBuffer`: a name, its own size, four reserved words, what counts its users
    /// up and down, and then the rest, with a pointer to the handle somewhere.
    words: [usize; 32],
    users: AtomicUsize,
    /// A `native_handle_t`: its own size, how many files and how many numbers, then those. The
    /// first file is the memory.
    _handle: Vec<i32>,
    _memory: Arc<OwnedFd>,
    /// The handle points to what Android notes about it.
    _model: Arc<Model>,
}

unsafe extern "C" fn use_shared(shared: *mut Shared) {
    (*shared).users.fetch_add(1, Ordering::Relaxed);
}

unsafe extern "C" fn leave_shared(shared: *mut Shared) {
    if (*shared).users.fetch_sub(1, Ordering::AcqRel) == 1 {
        drop(Box::from_raw(shared));
    }
}

/// Import `memory` as a real, Gralloc-registered `AHardwareBuffer` by round-tripping a template
/// `Model` through a Unix socketpair and swapping `fds[0]` (the pixel buffer) in `SCM_RIGHTS`.
///
/// Pixel's `mapper.pixel.so` (Gralloc5) tracks imported `native_handle_t*` pointers in an internal
/// table; raw-cloning `native_handle_t` without `importBuffer` aborts inside `getMetadata`.
fn share_imported<T>(
    memory: &Arc<OwnedFd>,
    size: (i32, i32),
    stride: i32,
    take: impl FnOnce(*const c_void) -> T,
) -> Option<T> {
    let model = Model::of(size).filter(|it| it.stride == stride)?;
    let send_ahb: extern "C" fn(*const AHardwareBuffer, i32) -> i32 =
        unsafe { symbol(WINDOW, c"AHardwareBuffer_sendHandleToUnixSocket") }?;
    let recv_ahb: extern "C" fn(i32, *mut *mut AHardwareBuffer) -> i32 =
        unsafe { symbol(WINDOW, c"AHardwareBuffer_recvHandleFromUnixSocket") }?;
    let release_ahb: extern "C" fn(*mut AHardwareBuffer) =
        unsafe { symbol(WINDOW, c"AHardwareBuffer_release") }?;
    let to_client: extern "C" fn(*mut AHardwareBuffer) -> *const c_void =
        unsafe { symbol(c"libEGL.so", c"eglGetNativeClientBufferANDROID") }?;

    let (tx, rx) = socketpair(
        AddressFamily::UNIX,
        SocketType::SEQPACKET,
        SocketFlags::CLOEXEC,
        None,
    )
    .ok()?;
    if send_ahb(model.buffer, tx.as_raw_fd()) != 0 {
        return None;
    }

    let mut payload = [0u8; 4096];
    let mut cmsg_space = [0u8; rustix::cmsg_space!(ScmRights(8))];
    let mut ancillary = RecvAncillaryBuffer::new(&mut cmsg_space);
    let received = recvmsg(
        &rx,
        &mut [IoSliceMut::new(&mut payload)],
        &mut ancillary,
        RecvFlags::CMSG_CLOEXEC,
    )
    .ok()?;
    let fds: Vec<OwnedFd> = ancillary
        .drain()
        .filter_map(|msg| match msg {
            RecvAncillaryMessage::ScmRights(iter) => Some(iter),
            _ => None,
        })
        .flatten()
        .collect();
    if fds.is_empty() {
        return None;
    }

    // Replace fds[0] (pixel dma-buf) with the guest's dma-buf; keep remaining fds (metadata fd).
    let mut out_fds: Vec<BorrowedFd<'_>> = Vec::with_capacity(fds.len());
    out_fds.push(memory.as_fd());
    for extra in &fds[1..] {
        out_fds.push(extra.as_fd());
    }

    let mut send_space = [0u8; rustix::cmsg_space!(ScmRights(8))];
    let mut send_ancillary = SendAncillaryBuffer::new(&mut send_space);
    if !send_ancillary.push(SendAncillaryMessage::ScmRights(&out_fds)) {
        return None;
    }
    sendmsg(
        &tx,
        &[IoSlice::new(&payload[..received.bytes])],
        &mut send_ancillary,
        SendFlags::empty(),
    )
    .ok()?;
    drop(fds);

    let mut imported = null_mut();
    if recv_ahb(rx.as_raw_fd(), &mut imported) != 0 || imported.is_null() {
        return None;
    }
    let client = to_client(imported);
    let result = (!client.is_null()).then(|| take(client));
    release_ahb(imported);
    result
}

/// Give Android's driver what Linux drew. It only knows how to read Android's own buffers: copy
/// one of those, with the memory of Linux in its place. `None` if Android has longer rows.
pub fn share<T>(
    memory: &Arc<OwnedFd>,
    size: (i32, i32),
    stride: i32,
    take: impl FnOnce(*const c_void) -> T,
) -> Option<T> {
    if is_mali() {
        return share_imported(memory, size, stride, take);
    }
    let model = Model::of(size).filter(|it| it.stride == stride)?;
    unsafe {
        let handle_of: extern "C" fn(*mut AHardwareBuffer) -> *const i32 =
            symbol(WINDOW, c"AHardwareBuffer_getNativeHandle")?;
        let words_of: extern "C" fn(*mut AHardwareBuffer) -> *const usize =
            symbol(c"libEGL.so", c"eglGetNativeClientBufferANDROID")?;

        let old = handle_of(model.buffer);
        let [_, files, numbers] = *old.cast::<[i32; 3]>();
        let mut handle = from_raw_parts(old, (3 + files + numbers) as usize).to_vec();
        handle[3] = memory.as_raw_fd();

        let from = words_of(model.buffer);
        let [_, size] = *from.cast::<[u32; 2]>();
        let mut words = [0; 32];
        let from = from_raw_parts(from, size as usize / 8);
        words.get_mut(..from.len())?.copy_from_slice(from);
        (words[5], words[6]) = (
            use_shared as *const () as usize,
            leave_shared as *const () as usize,
        );
        *words.iter_mut().find(|it| **it == old as usize)? = handle.as_ptr() as usize;

        let shared = Box::into_raw(Box::new(Shared {
            words,
            users: AtomicUsize::new(1),
            _handle: handle,
            _memory: memory.clone(),
            _model: model,
        }));
        let taken = take(shared.cast());
        leave_shared(shared);
        Some(taken)
    }
}
