//! Phase 3 wireless audio bridge: captures 48 kHz stereo S16LE PCM from the
//! host PipeWire daemon (monitor of `localdesktop-aaudio-sink`) by dynamically
//! loading the bundled `libpipewire-0.3.so` on Android API 30+, then feeds exact
//! 20 ms chunks into Android's `MediaCodec` Opus encoder (`WirelessAudioEncoder.java`).

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use jni::objects::{GlobalRef, JClass, JObject, JValue};
use jni::JNIEnv;
use libloading::Library;
use winit::platform::android::activity::AndroidApp;

use crate::android::utils::application_context::get_application_context;
use crate::core::config;
use crate::core::wireless::spa_pod::{build_audio_enum_format_pod, SPA_DIRECTION_INPUT};

const MIN_PIPEWIRE_API_LEVEL: c_int = 30;
const PIPEWIRE_RATE: u32 = 48_000;
const PIPEWIRE_CHANNELS: u32 = 2;
/// 20 ms at 48 kHz, 2 channels, 16-bit signed PCM = 960 * 2 * 2 = 3840 bytes.
const OPUS_FRAME_BYTES: usize = 3840;
const PW_ID_ANY: u32 = 0xffff_ffff;
const PW_VERSION_STREAM_EVENTS: u32 = 2;
const PW_STREAM_FLAG_AUTOCONNECT: u32 = 1 << 0;
const PW_STREAM_FLAG_MAP_BUFFERS: u32 = 1 << 2;

#[link(name = "android")]
extern "C" {
    fn android_get_device_api_level() -> c_int;
}

// ----------------------------------------------------------------------------
// Minimal PipeWire / SPA C ABI definitions (verified against bundled PipeWire 1.4.9)
// ----------------------------------------------------------------------------

#[repr(C)]
struct PwMainLoop {
    _private: [u8; 0],
}
#[repr(C)]
struct PwLoop {
    _private: [u8; 0],
}
#[repr(C)]
struct PwContext {
    _private: [u8; 0],
}
#[repr(C)]
struct PwCore {
    _private: [u8; 0],
}
#[repr(C)]
struct PwProperties {
    _private: [u8; 0],
}
#[repr(C)]
struct PwStream {
    _private: [u8; 0],
}
#[repr(C)]
struct SpaSource {
    _private: [u8; 0],
}
#[repr(C)]
struct SpaPod {
    _size: u32,
    _ty: u32,
}

#[repr(C)]
struct SpaList {
    next: *mut SpaList,
    prev: *mut SpaList,
}

#[repr(C)]
struct SpaCallbacks {
    funcs: *const c_void,
    data: *mut c_void,
}

#[repr(C)]
struct SpaHook {
    link: SpaList,
    cb: SpaCallbacks,
    removed: Option<unsafe extern "C" fn(*mut SpaHook)>,
    priv_: *mut c_void,
}

impl SpaHook {
    fn zeroed() -> Self {
        Self {
            link: SpaList {
                next: ptr::null_mut(),
                prev: ptr::null_mut(),
            },
            cb: SpaCallbacks {
                funcs: ptr::null(),
                data: ptr::null_mut(),
            },
            removed: None,
            priv_: ptr::null_mut(),
        }
    }
}

#[repr(C)]
struct SpaChunk {
    offset: u32,
    size: u32,
    stride: i32,
    flags: i32,
}

#[repr(C)]
struct SpaData {
    ty: u32,
    flags: u32,
    fd: i64,
    mapoffset: u32,
    maxsize: u32,
    data: *mut c_void,
    chunk: *mut SpaChunk,
}

#[repr(C)]
struct SpaBuffer {
    n_metas: u32,
    n_datas: u32,
    metas: *mut c_void,
    datas: *mut SpaData,
}

#[repr(C)]
struct PwBuffer {
    buffer: *mut SpaBuffer,
    user_data: *mut c_void,
    size: u64,
    requested: u64,
    time: u64,
}

#[repr(C)]
struct PwStreamEvents {
    version: u32,
    destroy: Option<unsafe extern "C" fn(*mut c_void)>,
    state_changed: Option<unsafe extern "C" fn(*mut c_void, c_int, c_int, *const c_char)>,
    control_info: Option<unsafe extern "C" fn(*mut c_void, u32, *const c_void)>,
    io_changed: Option<unsafe extern "C" fn(*mut c_void, u32, *mut c_void, u32)>,
    param_changed: Option<unsafe extern "C" fn(*mut c_void, u32, *const SpaPod)>,
    add_buffer: Option<unsafe extern "C" fn(*mut c_void, *mut PwBuffer)>,
    remove_buffer: Option<unsafe extern "C" fn(*mut c_void, *mut PwBuffer)>,
    process: Option<unsafe extern "C" fn(*mut c_void)>,
    drained: Option<unsafe extern "C" fn(*mut c_void)>,
    command: Option<unsafe extern "C" fn(*mut c_void, *const c_void)>,
    trigger_done: Option<unsafe extern "C" fn(*mut c_void)>,
}

type SpaEventCallback = unsafe extern "C" fn(*mut c_void, u64);

struct PipeWireApi {
    _lib: Library,
    pw_init: unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char),
    pw_main_loop_new: unsafe extern "C" fn(*const c_void) -> *mut PwMainLoop,
    pw_main_loop_destroy: unsafe extern "C" fn(*mut PwMainLoop),
    pw_main_loop_get_loop: unsafe extern "C" fn(*mut PwMainLoop) -> *mut PwLoop,
    pw_main_loop_run: unsafe extern "C" fn(*mut PwMainLoop) -> c_int,
    pw_main_loop_quit: unsafe extern "C" fn(*mut PwMainLoop) -> c_int,
    pw_loop_add_event:
        unsafe extern "C" fn(*mut PwLoop, SpaEventCallback, *mut c_void) -> *mut SpaSource,
    pw_loop_signal_event: unsafe extern "C" fn(*mut PwLoop, *mut SpaSource) -> c_int,
    pw_loop_destroy_source: unsafe extern "C" fn(*mut PwLoop, *mut SpaSource),
    pw_context_new:
        unsafe extern "C" fn(*mut PwLoop, *mut PwProperties, usize) -> *mut PwContext,
    pw_context_destroy: unsafe extern "C" fn(*mut PwContext),
    pw_context_connect:
        unsafe extern "C" fn(*mut PwContext, *mut PwProperties, usize) -> *mut PwCore,
    pw_properties_new_string: unsafe extern "C" fn(*const c_char) -> *mut PwProperties,
    pw_stream_new:
        unsafe extern "C" fn(*mut PwCore, *const c_char, *mut PwProperties) -> *mut PwStream,
    pw_stream_add_listener:
        unsafe extern "C" fn(*mut PwStream, *mut SpaHook, *const PwStreamEvents, *mut c_void),
    pw_stream_connect: unsafe extern "C" fn(
        *mut PwStream,
        u32,
        u32,
        u32,
        *mut *const SpaPod,
        u32,
    ) -> c_int,
    pw_stream_disconnect: unsafe extern "C" fn(*mut PwStream) -> c_int,
    pw_stream_destroy: unsafe extern "C" fn(*mut PwStream),
    pw_stream_dequeue_buffer: unsafe extern "C" fn(*mut PwStream) -> *mut PwBuffer,
    pw_stream_queue_buffer: unsafe extern "C" fn(*mut PwStream, *mut PwBuffer) -> c_int,
}

unsafe impl Send for PipeWireApi {}
unsafe impl Sync for PipeWireApi {}

static PW_API: OnceLock<Result<PipeWireApi, String>> = OnceLock::new();

unsafe fn load_sym<T: Copy>(lib: &Library, name: &[u8]) -> Result<T, String> {
    lib.get::<T>(name).map(|s| *s).map_err(|e| {
        format!(
            "missing PipeWire symbol {}: {e}",
            String::from_utf8_lossy(&name[..name.len() - 1])
        )
    })
}

fn pipewire_api() -> Result<&'static PipeWireApi, String> {
    let ctx = get_application_context();
    let lib_path = ctx.native_library_dir.join("libpipewire-0.3.so");

    let res = PW_API.get_or_init(|| {
        if unsafe { android_get_device_api_level() } < MIN_PIPEWIRE_API_LEVEL {
            return Err("PipeWire audio capture requires Android API 30+".into());
        }
        if !lib_path.exists() {
            return Err(format!("missing {}", lib_path.display()));
        }

        // Configure PipeWire client environment matching `pipewire_standalone_aaudio.rs`.
        let runtime_dir = PathBuf::from(config::arch_fs_root()).join("tmp");
        let config_dir = ctx.data_dir.join("pipewire-standalone-aaudio/config");
        let spa_dir = ctx.data_dir.join("pipewire-standalone-aaudio/spa-0.2");
        std::env::set_var("PIPEWIRE_RUNTIME_DIR", &runtime_dir);
        std::env::set_var("PIPEWIRE_CONFIG_DIR", &config_dir);
        std::env::set_var("PIPEWIRE_MODULE_DIR", &ctx.native_library_dir);
        std::env::set_var("SPA_PLUGIN_DIR", &spa_dir);

        unsafe {
            let lib = Library::new(&lib_path)
                .map_err(|e| format!("dlopen {} failed: {e}", lib_path.display()))?;
            let api = PipeWireApi {
                pw_init: load_sym(&lib, b"pw_init\0")?,
                pw_main_loop_new: load_sym(&lib, b"pw_main_loop_new\0")?,
                pw_main_loop_destroy: load_sym(&lib, b"pw_main_loop_destroy\0")?,
                pw_main_loop_get_loop: load_sym(&lib, b"pw_main_loop_get_loop\0")?,
                pw_main_loop_run: load_sym(&lib, b"pw_main_loop_run\0")?,
                pw_main_loop_quit: load_sym(&lib, b"pw_main_loop_quit\0")?,
                pw_loop_add_event: load_sym(&lib, b"pw_loop_add_event\0")?,
                pw_loop_signal_event: load_sym(&lib, b"pw_loop_signal_event\0")?,
                pw_loop_destroy_source: load_sym(&lib, b"pw_loop_destroy_source\0")?,
                pw_context_new: load_sym(&lib, b"pw_context_new\0")?,
                pw_context_destroy: load_sym(&lib, b"pw_context_destroy\0")?,
                pw_context_connect: load_sym(&lib, b"pw_context_connect\0")?,
                pw_properties_new_string: load_sym(&lib, b"pw_properties_new_string\0")?,
                pw_stream_new: load_sym(&lib, b"pw_stream_new\0")?,
                pw_stream_add_listener: load_sym(&lib, b"pw_stream_add_listener\0")?,
                pw_stream_connect: load_sym(&lib, b"pw_stream_connect\0")?,
                pw_stream_disconnect: load_sym(&lib, b"pw_stream_disconnect\0")?,
                pw_stream_destroy: load_sym(&lib, b"pw_stream_destroy\0")?,
                pw_stream_dequeue_buffer: load_sym(&lib, b"pw_stream_dequeue_buffer\0")?,
                pw_stream_queue_buffer: load_sym(&lib, b"pw_stream_queue_buffer\0")?,
                _lib: lib,
            };
            (api.pw_init)(ptr::null_mut(), ptr::null_mut());
            Ok(api)
        }
    });

    match res {
        Ok(api) => Ok(api),
        Err(err) => Err(err.clone()),
    }
}

/// True when the device supports PipeWire + Android MediaCodec Opus encoding (API 30+).
pub fn is_supported() -> bool {
    if unsafe { android_get_device_api_level() } < MIN_PIPEWIRE_API_LEVEL {
        return false;
    }
    let ctx = get_application_context();
    ctx.native_library_dir.join("libpipewire-0.3.so").exists()
}

struct QuitSignal {
    api: &'static PipeWireApi,
    pw_loop: *mut PwLoop,
    event_source: *mut SpaSource,
}

unsafe impl Send for QuitSignal {}

struct ActiveAudioCapture {
    stop_flag: Arc<AtomicBool>,
    quit_signal: Arc<Mutex<Option<QuitSignal>>>,
    join: Option<JoinHandle<()>>,
}

static ACTIVE: Mutex<Option<ActiveAudioCapture>> = Mutex::new(None);

/// Start capturing PipeWire monitor audio and feeding it into `WirelessAudioEncoder`.
pub fn start(android_app: AndroidApp) {
    stop();

    if !is_supported() {
        log::info!("[WirelessAudio] unavailable on this device (requires Android 11+ and PipeWire)");
        return;
    }

    let stop_flag = Arc::new(AtomicBool::new(false));
    let quit_signal: Arc<Mutex<Option<QuitSignal>>> = Arc::new(Mutex::new(None));

    let thread_stop = Arc::clone(&stop_flag);
    let thread_quit = Arc::clone(&quit_signal);

    let handle = thread::Builder::new()
        .name("wireless-audio-pw".into())
        .spawn(move || {
            if let Err(err) = run_capture_thread(&android_app, thread_stop, thread_quit) {
                log::warn!("[WirelessAudio] capture ended: {err}");
            }
        });

    match handle {
        Ok(join) => {
            *ACTIVE.lock().unwrap() = Some(ActiveAudioCapture {
                stop_flag,
                quit_signal,
                join: Some(join),
            });
        }
        Err(err) => log::warn!("[WirelessAudio] failed to spawn capture thread: {err}"),
    }
}

/// Stop capturing PipeWire audio and release the Opus encoder.
pub fn stop() {
    let active = ACTIVE.lock().unwrap().take();
    let Some(mut active) = active else {
        return;
    };
    active.stop_flag.store(true, Ordering::SeqCst);
    if let Some(sig) = active.quit_signal.lock().unwrap().as_ref() {
        unsafe {
            (sig.api.pw_loop_signal_event)(sig.pw_loop, sig.event_source);
        }
    }
    if let Some(join) = active.join.take() {
        if join.thread().id() != thread::current().id() {
            let _ = join.join();
        }
    }
}

struct CaptureContext {
    api: &'static PipeWireApi,
    stream: *mut PwStream,
    jvm: jni::JavaVM,
    encoder_class: GlobalRef,
    pcm_accum: Vec<u8>,
    frame_index: u64,
    stop_flag: Arc<AtomicBool>,
}

unsafe extern "C" fn on_quit_event(data: *mut c_void, _count: u64) {
    let main_loop = data as *mut PwMainLoop;
    if let Ok(api) = pipewire_api() {
        (api.pw_main_loop_quit)(main_loop);
    }
}

unsafe extern "C" fn on_stream_state_changed(
    _data: *mut c_void,
    old: c_int,
    state: c_int,
    error: *const c_char,
) {
    let err_str = if error.is_null() {
        ""
    } else {
        CStr::from_ptr(error).to_str().unwrap_or("")
    };
    log::info!("[WirelessAudio] PipeWire stream state {old} -> {state} {err_str}");
}

unsafe extern "C" fn on_stream_process(data: *mut c_void) {
    let ctx = &mut *(data as *mut CaptureContext);
    let pw_buf = (ctx.api.pw_stream_dequeue_buffer)(ctx.stream);
    if pw_buf.is_null() {
        return;
    }

    if !ctx.stop_flag.load(Ordering::Relaxed) {
        let spa_buf = (*pw_buf).buffer;
        if !spa_buf.is_null() && (*spa_buf).n_datas > 0 && !(*spa_buf).datas.is_null() {
            let d = &*(*spa_buf).datas;
            if !d.data.is_null() && !d.chunk.is_null() {
                let chunk = &*d.chunk;
                let offset = (chunk.offset as usize).min(d.maxsize as usize);
                let size = (chunk.size as usize).min((d.maxsize as usize).saturating_sub(offset));
                if size > 0 {
                    let bytes =
                        std::slice::from_raw_parts((d.data as *const u8).add(offset), size);
                    ctx.pcm_accum.extend_from_slice(bytes);
                }
            }
        }
    }

    (ctx.api.pw_stream_queue_buffer)(ctx.stream, pw_buf);

    if ctx.pcm_accum.len() >= OPUS_FRAME_BYTES && !ctx.stop_flag.load(Ordering::Relaxed) {
        if let Ok(mut env) = ctx.jvm.attach_current_thread_permanently() {
            let class = <&JClass>::from(ctx.encoder_class.as_obj());
            while ctx.pcm_accum.len() >= OPUS_FRAME_BYTES {
                let pts_us = ctx.frame_index.saturating_mul(20_000) as i64;
                ctx.frame_index = ctx.frame_index.wrapping_add(1);
                if let Ok(arr) = env.byte_array_from_slice(&ctx.pcm_accum[..OPUS_FRAME_BYTES]) {
                    let res = env.call_static_method(
                        class,
                        "feedPcm",
                        "([BJ)V",
                        &[JValue::Object(&JObject::from(arr)), JValue::Long(pts_us)],
                    );
                    if let Err(err) = res {
                        log::debug!("[WirelessAudio] feedPcm failed: {err}");
                        let _ = env.exception_clear();
                    }
                }
                ctx.pcm_accum.drain(..OPUS_FRAME_BYTES);
            }
        }
    }
}

fn load_encoder_class(env: &mut JNIEnv, android_app: &AndroidApp) -> Result<GlobalRef, String> {
    let activity = unsafe { JObject::from_raw(android_app.activity_as_ptr() as jni::sys::jobject) };
    let loader = env
        .call_method(&activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
        .map_err(|e| format!("getClassLoader: {e}"))?
        .l()
        .map_err(|e| format!("getClassLoader l: {e}"))?;
    let name = env
        .new_string("io.github.localdesktop.WirelessAudioEncoder")
        .map_err(|e| format!("new_string: {e}"))?;
    let class = env
        .call_method(
            &loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[(&name).into()],
        )
        .map_err(|e| format!("loadClass WirelessAudioEncoder: {e}"))?
        .l()
        .map_err(|e| format!("loadClass l: {e}"))?;
    env.new_global_ref(class)
        .map_err(|e| format!("new_global_ref: {e}"))
}

fn run_capture_thread(
    android_app: &AndroidApp,
    stop_flag: Arc<AtomicBool>,
    quit_signal: Arc<Mutex<Option<QuitSignal>>>,
) -> Result<(), String> {
    // Wait briefly for the PipeWire daemon socket to be ready.
    let socket_path = PathBuf::from(config::arch_fs_root()).join("tmp/pipewire-0");
    for _ in 0..30 {
        if stop_flag.load(Ordering::Relaxed) {
            return Ok(());
        }
        if socket_path.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    if !socket_path.exists() {
        return Err(format!("PipeWire socket not ready at {}", socket_path.display()));
    }

    let api = pipewire_api()?;
    let jvm = unsafe { jni::JavaVM::from_raw(android_app.vm_as_ptr() as *mut jni::sys::JavaVM) }
        .map_err(|e| format!("JavaVM::from_raw: {e}"))?;

    let encoder_class = {
        let mut env = jvm
            .attach_current_thread()
            .map_err(|e| format!("attach_current_thread: {e}"))?;
        let cls = load_encoder_class(&mut env, android_app)?;
        let started = env
            .call_static_method(
                <&JClass>::from(cls.as_obj()),
                "start",
                "(II)Z",
                &[
                    JValue::Int(PIPEWIRE_RATE as i32),
                    JValue::Int(PIPEWIRE_CHANNELS as i32),
                ],
            )
            .and_then(|v| v.z())
            .unwrap_or_else(|e| {
                log::warn!("[WirelessAudio] WirelessAudioEncoder.start failed: {e}");
                let _ = env.exception_clear();
                false
            });
        if !started {
            return Err("Android Opus MediaCodec encoder unavailable".into());
        }
        cls
    };

    struct EncoderGuard {
        jvm: jni::JavaVM,
        cls: GlobalRef,
    }
    impl Drop for EncoderGuard {
        fn drop(&mut self) {
            if let Ok(mut env) = self.jvm.attach_current_thread() {
                let _ = env.call_static_method(
                    <&JClass>::from(self.cls.as_obj()),
                    "stop",
                    "()V",
                    &[],
                );
                let _ = env.exception_clear();
            }
        }
    }
    let _encoder_guard = EncoderGuard {
        jvm: unsafe { jni::JavaVM::from_raw(android_app.vm_as_ptr() as *mut jni::sys::JavaVM) }
            .map_err(|e| format!("JavaVM clone: {e}"))?,
        cls: encoder_class.clone(),
    };

    unsafe {
        let main_loop = (api.pw_main_loop_new)(ptr::null());
        if main_loop.is_null() {
            return Err("pw_main_loop_new failed".into());
        }
        let pw_loop = (api.pw_main_loop_get_loop)(main_loop);
        let event_source = (api.pw_loop_add_event)(pw_loop, on_quit_event, main_loop.cast());

        {
            let mut slot = quit_signal.lock().unwrap();
            *slot = Some(QuitSignal {
                api,
                pw_loop,
                event_source,
            });
            if stop_flag.load(Ordering::Relaxed) {
                (api.pw_loop_signal_event)(pw_loop, event_source);
            }
        }

        let context = (api.pw_context_new)(pw_loop, ptr::null_mut(), 0);
        if context.is_null() {
            *quit_signal.lock().unwrap() = None;
            if !event_source.is_null() {
                (api.pw_loop_destroy_source)(pw_loop, event_source);
            }
            (api.pw_main_loop_destroy)(main_loop);
            return Err("pw_context_new failed".into());
        }

        let core = (api.pw_context_connect)(context, ptr::null_mut(), 0);
        if core.is_null() {
            *quit_signal.lock().unwrap() = None;
            (api.pw_context_destroy)(context);
            if !event_source.is_null() {
                (api.pw_loop_destroy_source)(pw_loop, event_source);
            }
            (api.pw_main_loop_destroy)(main_loop);
            return Err("pw_context_connect failed".into());
        }

        let props_str = CString::new(
            "media.type=Audio media.category=Capture media.role=Music \
             stream.capture.sink=true target.object=localdesktop-aaudio-sink \
             node.name=localdesktop-wireless-capture \
             audio.rate=48000 audio.channels=2",
        )
        .unwrap();
        let props = (api.pw_properties_new_string)(props_str.as_ptr());
        let stream_name = CString::new("localdesktop-wireless-capture").unwrap();
        let stream = (api.pw_stream_new)(core, stream_name.as_ptr(), props);
        if stream.is_null() {
            *quit_signal.lock().unwrap() = None;
            (api.pw_context_destroy)(context);
            if !event_source.is_null() {
                (api.pw_loop_destroy_source)(pw_loop, event_source);
            }
            (api.pw_main_loop_destroy)(main_loop);
            return Err("pw_stream_new failed".into());
        }

        let mut capture_ctx = Box::new(CaptureContext {
            api,
            stream,
            jvm,
            encoder_class,
            pcm_accum: Vec::with_capacity(OPUS_FRAME_BYTES * 2),
            frame_index: 0,
            stop_flag: Arc::clone(&stop_flag),
        });
        let mut hook = Box::new(SpaHook::zeroed());
        let events = PwStreamEvents {
            version: PW_VERSION_STREAM_EVENTS,
            destroy: None,
            state_changed: Some(on_stream_state_changed),
            control_info: None,
            io_changed: None,
            param_changed: None,
            add_buffer: None,
            remove_buffer: None,
            process: Some(on_stream_process),
            drained: None,
            command: None,
            trigger_done: None,
        };

        (api.pw_stream_add_listener)(
            stream,
            hook.as_mut(),
            &events,
            (capture_ctx.as_mut() as *mut CaptureContext).cast(),
        );

        let pod_bytes = build_audio_enum_format_pod(PIPEWIRE_RATE, PIPEWIRE_CHANNELS);
        let mut param_ptrs = [pod_bytes.as_ptr() as *const SpaPod];
        let rc = (api.pw_stream_connect)(
            stream,
            SPA_DIRECTION_INPUT,
            PW_ID_ANY,
            PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS,
            param_ptrs.as_mut_ptr(),
            1,
        );

        if rc == 0 && !stop_flag.load(Ordering::Relaxed) {
            log::info!("[WirelessAudio] PipeWire monitor capture running (48kHz stereo -> Opus)");
            (api.pw_main_loop_run)(main_loop);
        } else {
            log::warn!("[WirelessAudio] pw_stream_connect returned {rc}");
        }

        *quit_signal.lock().unwrap() = None;
        (api.pw_stream_disconnect)(stream);
        (api.pw_stream_destroy)(stream);
        drop(hook);
        drop(capture_ctx);
        (api.pw_context_destroy)(context);
        if !event_source.is_null() {
            (api.pw_loop_destroy_source)(pw_loop, event_source);
        }
        (api.pw_main_loop_destroy)(main_loop);
    }

    Ok(())
}
