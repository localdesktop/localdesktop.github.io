//! Game controllers, for Linux programs. Android tells us what the user does with them, and we
//! tell each program that reads one: see `proot/src/ext/controller.rs`. There all of them are Xbox
//! controllers, whatever they are here. `Controllers.java` knows which are connected.

use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{symlink, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, MutexGuard, PoisonError,
    },
};

use android_activity::input::{Axis, Keycode};
use jni::{
    objects::{JClass, JFloatArray, JIntArray},
    sys::jint,
    JNIEnv,
};
use rustix::{
    fs::OFlags,
    io::Errno,
    time::{clock_gettime, ClockId},
};

use super::utils::application_context::get_application_context;
use crate::core::config::arch_fs_root;

const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const LEFT_TRIGGER: u16 = 2;
const RIGHT_TRIGGER: u16 = 5;

/// Empty until Linux is installed.
static CONTROLLERS: Mutex<Vec<Controller>> = Mutex::new(Vec::new());
/// Whether a Linux app or the Terminal has the keys. Otherwise the controllers do nothing.
static HEARD: AtomicBool = AtomicBool::new(true);
/// Since `was_used` was called last.
static USED: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Controller {
    number: usize,
    /// Android's number of what is connected.
    device: Option<i32>,
    /// What programs know, by the type and code of Linux.
    state: BTreeMap<(u16, u16), i32>,
    /// What Android said last, by the code of Linux.
    axes: [(u16, i32); 8],
    /// Its triggers aren't just buttons.
    has_triggers: bool,
}

fn controllers() -> MutexGuard<'static, Vec<Controller>> {
    CONTROLLERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `/dev/input`. The folder of a controller that isn't connected is hidden, here and below.
fn devices() -> PathBuf {
    get_application_context().data_dir.join("controllers")
}

/// `/sys/class/input`, where libudev looks.
fn descriptions() -> PathBuf {
    PathBuf::from(arch_fs_root()).join("sys/class/input")
}

/// Once Linux is installed.
fn prepare() -> MutexGuard<'static, Vec<Controller>> {
    let mut controllers = controllers();
    if controllers.is_empty() {
        let _ = fs::remove_dir_all(devices());
        let _ = fs::remove_dir_all(descriptions());
        for number in 0..4 {
            if let Err(error) = describe(number) {
                log::error!("No game controller {number}: {error}");
            }
            controllers.push(Controller {
                number,
                ..Default::default()
            });
        }
        // Firefox takes X for Y without the name of the driver.
        let _ = symlink("xpad", descriptions().join("driver"));
    }
    controllers
}

fn describe(number: usize) -> io::Result<()> {
    let name = format!(".event{number}");
    fs::create_dir_all(devices().join(&name))?;
    let about = descriptions().join(name);
    fs::create_dir_all(&about)?;
    let minor = 64 + number;
    let device = format!("MAJOR=13\nMINOR={minor}\nDEVNAME=input/event{number}\n");
    fs::write(about.join("uevent"), device + "ID_INPUT_JOYSTICK=1\n")?;
    // Only the name counts.
    symlink("input", about.join("subsystem"))
}

/// Before the session starts. Only the desktop's process does it: the settings in App info have
/// their own, and would take away what is connected.
pub fn start() {
    drop(prepare());
}

/// Options of PRoot.
pub fn binds() -> [String; 2] {
    [
        format!("--bind={}:/dev/input", devices().display()),
        format!("--bind={}:/sys/class/input", descriptions().display()),
    ]
}

pub fn was_used() -> bool {
    USED.swap(false, Ordering::Relaxed)
}

pub fn set_heard(heard: bool) {
    if HEARD.swap(heard, Ordering::Relaxed) && !heard {
        let_go();
    }
}

/// Android may not tell when the user lets go of what is pressed.
pub fn let_go() {
    controllers().iter_mut().for_each(Controller::let_go);
}

/// Returns whether it was a key of a controller, which nobody else gets.
pub fn on_key(device: i32, key: Keycode, pressed: bool) -> bool {
    use Keycode::*;
    let (kind, code, value) = match key {
        ButtonA => (EV_KEY, 0x130, 1),
        ButtonB => (EV_KEY, 0x131, 1),
        ButtonX => (EV_KEY, 0x133, 1),
        ButtonY => (EV_KEY, 0x134, 1),
        ButtonL1 => (EV_KEY, 0x136, 1),
        ButtonR1 => (EV_KEY, 0x137, 1),
        ButtonSelect | Back => (EV_KEY, 0x13a, 1),
        ButtonStart | Menu => (EV_KEY, 0x13b, 1),
        ButtonMode => (EV_KEY, 0x13c, 1),
        ButtonThumbl => (EV_KEY, 0x13d, 1),
        ButtonThumbr => (EV_KEY, 0x13e, 1),
        ButtonL2 => (EV_ABS, LEFT_TRIGGER, 255),
        ButtonR2 => (EV_ABS, RIGHT_TRIGGER, 255),
        DpadLeft => (EV_ABS, 0x10, -1),
        DpadRight => (EV_ABS, 0x10, 1),
        DpadUp => (EV_ABS, 0x11, -1),
        DpadDown => (EV_ABS, 0x11, 1),
        _ => return false,
    };
    let known = change(device, |it| {
        if !(it.has_triggers && matches!(key, ButtonL2 | ButtonR2)) {
            it.state
                .insert((kind, code), if pressed { value } else { 0 });
        }
    });
    // Those of a fifth controller do nothing: with B Android would go back.
    known || !matches!(key, Back | Menu | DpadLeft | DpadRight | DpadUp | DpadDown)
}

/// `axes` has a value for each axis of Android.
pub fn on_motion(device: i32, axes: [f32; 24]) {
    let at = |axis: Axis| axes[u32::from(axis) as usize];
    let stick = |axis| (at(axis) * 32767.0) as i32;
    let trigger = |axis, other| (at(axis).max(at(other)) * 255.0) as i32;
    let now = [
        (0, stick(Axis::X)),
        (1, stick(Axis::Y)),
        (3, stick(Axis::Z)),
        (4, stick(Axis::Rz)),
        (0x10, at(Axis::HatX) as i32),
        (0x11, at(Axis::HatY) as i32),
        (LEFT_TRIGGER, trigger(Axis::Ltrigger, Axis::Brake)),
        (RIGHT_TRIGGER, trigger(Axis::Rtrigger, Axis::Gas)),
    ];
    change(device, |it| {
        it.has_triggers |= now[6].1 != 0 || now[7].1 != 0;
        // The others may be where a button put them.
        let moved = now
            .iter()
            .zip(it.axes)
            .filter(|(now, last)| now.1 != last.1);
        let moved = moved.map(|((code, value), _)| ((EV_ABS, *code), *value));
        it.state.extend(moved);
        it.axes = now;
    });
}

/// Returns whether Linux has the device.
fn change(device: i32, change: impl FnOnce(&mut Controller)) -> bool {
    USED.store(true, Ordering::Relaxed);
    let mut controllers = controllers();
    let Some(it) = controllers.iter_mut().find(|it| it.device == Some(device)) else {
        return false;
    };
    if HEARD.load(Ordering::Relaxed) {
        let before = it.state.clone();
        change(it);
        if it.state != before {
            it.send();
        }
    }
    true
}

impl Controller {
    /// Connects it to a device, or hides it. Programs that still read it go on when it is back.
    fn set_device(&mut self, device: Option<i32>) -> io::Result<()> {
        let is_shown = self.device.is_some();
        self.device = device;
        self.has_triggers = false;
        if is_shown == device.is_some() {
            return Ok(());
        }
        let shown = format!("event{}", self.number);
        let hidden = format!(".{shown}");
        let (from, to) = if is_shown {
            (shown, hidden)
        } else {
            (hidden, shown)
        };
        // Programs look for the description once they see the device.
        for folder in [descriptions(), devices()] {
            fs::rename(folder.join(&from), folder.join(&to))?;
        }
        Ok(())
    }

    fn let_go(&mut self) {
        self.axes = Default::default();
        if self.state.values().any(|it| *it != 0) {
            self.state.values_mut().for_each(|it| *it = 0);
            self.send();
        }
    }

    /// All of it, as a program may have missed something.
    fn send(&self) {
        let now = clock_gettime(ClockId::Monotonic);
        let time = [now.tv_sec.to_ne_bytes(), (now.tv_nsec / 1000).to_ne_bytes()].concat();
        // Each is a `struct input_event`, and the last a `SYN_REPORT`.
        let mut events = Vec::new();
        for ((kind, code), value) in self.state.iter().chain([(&(0, 0), &0)]) {
            events.extend_from_slice(&time);
            events.extend([kind.to_ne_bytes(), code.to_ne_bytes()].concat());
            events.extend(value.to_ne_bytes());
        }
        let folder = devices().join(format!("event{}", self.number));
        for fifo in fs::read_dir(folder).into_iter().flatten().flatten() {
            let told = tell(&fifo.path(), &events);
            // Nobody reads it any more.
            if told.is_err_and(|it| it.raw_os_error() == Some(Errno::NXIO.raw_os_error())) {
                let _ = fs::remove_file(fifo.path());
            }
        }
    }
}

/// Never waits. All of the events arrive or none, as they are less than a page.
fn tell(fifo: &Path, events: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options
        .write(true)
        .custom_flags(OFlags::NONBLOCK.bits() as i32);
    if options.open(fifo)?.write_all(events).is_ok() {
        return Ok(());
    }
    // Full, as the program sleeps, and what is in there long over. One `read` leaves no half event.
    let mut full = options.read(true).open(fifo)?;
    drop(full.read(&mut vec![0; 24 * 4096]));
    full.write_all(events)
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_Controllers_nativeOnChanged(
    env: JNIEnv,
    _class: JClass,
    devices: JIntArray,
) {
    let mut ids = vec![0; env.get_array_length(&devices).unwrap_or(0) as usize];
    let _ = env.get_int_array_region(&devices, 0, &mut ids);
    let mut controllers = prepare();
    let known: Vec<_> = controllers.iter().filter_map(|it| it.device).collect();
    let mut added = ids.iter().copied().filter(|id| !known.contains(id));
    for it in controllers.iter_mut() {
        if !it.device.is_some_and(|id| ids.contains(&id)) {
            it.let_go();
            if let Err(error) = it.set_device(added.next()) {
                log::error!("Failed to show or hide a game controller: {error}");
            }
        }
    }
}

/// In another window than the desktop's.
#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_Controllers_nativeOnMotion(
    env: JNIEnv,
    _class: JClass,
    device: jint,
    axes: JFloatArray,
) {
    let mut all = [0.0; 24];
    let _ = env.get_float_array_region(&axes, 0, &mut all);
    on_motion(device, all);
}
