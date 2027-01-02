//! What Linux has to know about the phone's GPU.

use std::{
    ffi::{c_void, CStr},
    fs::File,
    io,
    os::fd::{AsRawFd, OwnedFd},
    ptr::{from_mut, null_mut},
    slice::from_raw_parts,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex, OnceLock, PoisonError, Weak,
    },
};

use ndk_sys::{AHardwareBuffer, AHardwareBuffer_Desc};
use rustix::mm::{mmap, munmap, MapFlags, ProtFlags};

use crate::android::utils::ndk::symbol;

/// The GPU of phones with a Qualcomm chip, the only one that Android lets apps open. PRoot makes
/// it one that Linux knows (see `proot/src/gpu.rs`).
pub const GPU: &str = "/dev/kgsl-3d0";

const GET_PROPERTY: u32 = 0xc018_0902;
const DEVICE_INFO: u64 = 1;
const NEW_MEMORY: u32 = 0xc030_0934;
const NEW_CONTEXT: u32 = 0xc008_0913;
const RUN: u32 = 0xc040_094a;
const WAIT: u32 = 0x400c_0907;
const ION_HEAP_QUERY: u32 = 0xc018_4908;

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

/// Whether Linux can use the GPU.
pub fn has_gpu() -> bool {
    problem().is_none()
}

/// Why it can't. Mesa knows the ones since Adreno 6xx, and Android has to have a way to get memory
/// that processes can share.
pub fn problem() -> Option<&'static str> {
    static PROBLEM: OnceLock<Option<&str>> = OnceLock::new();
    *PROBLEM.get_or_init(|| {
        let shares = File::open("/dev/dma_heap/system").is_ok()
            || File::open("/dev/ion")
                .is_ok_and(|ion| request(&ion, ION_HEAP_QUERY, [0u64; 3].as_mut_ptr().cast()));
        log::info!("GPU {:x?}, shares memory: {shares}", chip());
        match chip() {
            None => Some("Android only lets Linux use the graphics chips of Snapdragon phones"),
            Some(chip) if chip >> 24 < 6 => Some("The graphics chip of this phone is too old"),
            Some(_) if !shares => Some("Android doesn't let Linux share graphics memory"),
            Some(_) => None,
        }
    })
}

/// What it is called, such as `Adreno 660`. Newer ones, from 740 on, have other numbers.
pub fn name() -> Option<String> {
    let [generation, model, patch, _] = chip()?.to_be_bytes();
    (generation < 8 && model < 10 && patch < 10)
        .then(|| format!("Adreno {generation}{model}{patch}"))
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

/// Give Android's driver what Linux drew. It only knows how to read Android's own buffers: copy
/// one of those, with the memory of Linux in its place. `None` if Android has longer rows.
pub fn share<T>(
    memory: &Arc<OwnedFd>,
    size: (i32, i32),
    stride: i32,
    take: impl FnOnce(*const c_void) -> T,
) -> Option<T> {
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
