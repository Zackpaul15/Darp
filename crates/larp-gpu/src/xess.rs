//! Intel XeSS Super Resolution through the D3D12 ABI in XeSS SDK 3.0.2.
//! The optional vendor runtime is loaded from the core executable's xess folder.

use std::collections::HashMap;
use std::ffi::{c_void, CStr};
use std::os::windows::ffi::OsStrExt;
use std::ptr::null_mut;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

use windows::core::Interface;
use windows_sys::Win32::Foundation::FreeLibrary;
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

use crate::dlss;
use crate::ffx;
use crate::fsr::{DispatchUpscale, legacy_state};
use crate::object::This;

pub(crate) const CARD_UPSCALING: &str = "layer: XeSS upscaling";
const QUALITY_AA: i32 = 106;
const QUALITY_ULTRA_PLUS: i32 = 105;
const QUALITY_QUALITY: i32 = 103;
const QUALITY_BALANCED: i32 = 102;
const QUALITY_PERFORMANCE: i32 = 101;
const QUALITY_ULTRA_PERFORMANCE: i32 = 100;

const HIGH_RES_MV: u32 = 1 << 0;
const INVERTED_DEPTH: u32 = 1 << 1;
const LDR_COLOR: u32 = 1 << 6;
const JITTERED_MV: u32 = 1 << 7;
const AUTO_EXPOSURE: u32 = 1 << 8;

type Handle = *mut c_void;
type Create = unsafe extern "C" fn(*mut c_void, *mut Handle) -> i32;
type Destroy = unsafe extern "C" fn(Handle) -> i32;
type Version = unsafe extern "C" fn(*mut [u16; 4]) -> i32;
type Init = unsafe extern "C" fn(Handle, *const InitParams) -> i32;
type Execute = unsafe extern "C" fn(Handle, *mut c_void, *const ExecuteParams) -> i32;
type InputSize = unsafe extern "C" fn(
    Handle, *const [u32; 2], i32, *mut [u32; 2], *mut [u32; 2], *mut [u32; 2],
) -> i32;
type VelocityScale = unsafe extern "C" fn(Handle, f32, f32) -> i32;
type ExposureMultiplier = unsafe extern "C" fn(Handle, f32) -> i32;

#[repr(C)]
struct InitParams {
    output: [u32; 2],
    quality: i32,
    flags: u32,
    creation_node_mask: u32,
    visible_node_mask: u32,
    buffer_heap: *mut c_void,
    buffer_heap_offset: u64,
    texture_heap: *mut c_void,
    texture_heap_offset: u64,
    pipeline_library: *mut c_void,
}

#[repr(C)]
struct ExecuteParams {
    color: *mut c_void,
    velocity: *mut c_void,
    depth: *mut c_void,
    exposure: *mut c_void,
    responsive_mask: *mut c_void,
    output: *mut c_void,
    jitter: [f32; 2],
    exposure_scale: f32,
    reset_history: u32,
    input_size: [u32; 2],
    color_base: [u32; 2],
    velocity_base: [u32; 2],
    depth_base: [u32; 2],
    responsive_mask_base: [u32; 2],
    reserved: [u32; 2],
    output_base: [u32; 2],
    descriptor_heap: *mut c_void,
    descriptor_heap_offset: u32,
}

const _: () = {
    assert!(std::mem::size_of::<InitParams>() == 64);
    assert!(std::mem::offset_of!(InitParams, buffer_heap) == 24);
    assert!(std::mem::size_of::<ExecuteParams>() == 136);
    assert!(std::mem::offset_of!(ExecuteParams, jitter) == 48);
    assert!(std::mem::offset_of!(ExecuteParams, descriptor_heap) == 120);
};

#[derive(Clone, Copy)]
struct Api {
    create: Create,
    destroy: Destroy,
    version: Version,
    init: Init,
    execute: Execute,
    input_size: InputSize,
    velocity_scale: VelocityScale,
    exposure_multiplier: ExposureMultiplier,
}

struct Module(usize);

impl Drop for Module {
    fn drop(&mut self) {
        // SAFETY: this owns the loader reference.
        unsafe { FreeLibrary(self.0 as _) };
    }
}

impl Module {
    fn export(&self, name: &CStr) -> Result<unsafe extern "system" fn() -> isize, String> {
        // SAFETY: valid module and a terminated export name.
        unsafe { GetProcAddress(self.0 as _, name.as_ptr().cast()) }
            .ok_or_else(|| format!("libxess.dll has no {}", name.to_string_lossy()))
    }
}

struct OwnedContext {
    handle: usize,
    destroy: Destroy,
}

impl OwnedContext {
    fn create(api: Api) -> Result<Self, String> {
        let host = crate::host::host().ok_or("no host D3D12 device")?;
        let mut handle = null_mut();
        // SAFETY: a live D3D12 device and the SDK's output slot.
        check("D3D12 context creation", unsafe { (api.create)(host.device.as_raw(), &mut handle) })?;
        if handle.is_null() {
            return Err("D3D12 context creation returned no handle".into());
        }
        Ok(Self { handle: handle as usize, destroy: api.destroy })
    }

    fn raw(&self) -> Handle {
        self.handle as Handle
    }
}

impl Drop for OwnedContext {
    fn drop(&mut self) {
        // SAFETY: this owns the context, and any recorded lists hold it until retirement.
        let result = unsafe { (self.destroy)(self.raw()) };
        if result < 0 {
            tracing::warn!(result, "XeSS: context destruction failed");
        }
    }
}

type SizeKey = ([u32; 2], i32);

struct Runtime {
    api: Api,
    probe: OwnedContext,
    contexts: HashMap<usize, OwnedContext>,
    version: String,
    _module: Module,
}

type Job = Box<dyn FnOnce(&mut Runtime) + Send>;

/// The SDK requires calls on the thread that initialized the context.
/// List recording remains exclusive to the caller until its job returns.
struct Worker {
    jobs: Sender<Job>,
    version: String,
    size: Mutex<Option<(SizeKey, Option<[u32; 2]>)>>,
}

static WORKER: OnceLock<Result<Worker, String>> = OnceLock::new();
static FAILED: OnceLock<String> = OnceLock::new();

fn check(operation: &str, result: i32) -> Result<(), String> {
    if result >= 0 { Ok(()) } else { Err(format!("{operation} returned {result}")) }
}

fn load() -> Result<Runtime, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let path = exe.parent().ok_or("no executable directory")?.join("xess").join("libxess.dll");
    if !path.is_file() {
        return Err(format!("no {}", path.display()));
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: absolute, terminated path. Dependencies search the SDK folder or System32.
    let module = unsafe {
        LoadLibraryExW(
            wide.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    if module.is_null() {
        return Err(format!("{} could not be loaded: {}", path.display(), std::io::Error::last_os_error()));
    }
    let module = Module(module as usize);
    macro_rules! function {
        ($name:expr, $sig:ty) => {{
            let symbol = module.export($name)?;
            // SAFETY: this is the published x64 SDK signature for the named export.
            unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, $sig>(symbol) }
        }};
    }
    let api = Api {
        create: function!(c"xessD3D12CreateContext", Create),
        destroy: function!(c"xessDestroyContext", Destroy),
        version: function!(c"xessGetVersion", Version),
        init: function!(c"xessD3D12Init", Init),
        execute: function!(c"xessD3D12Execute", Execute),
        input_size: function!(c"xessGetOptimalInputResolution", InputSize),
        velocity_scale: function!(c"xessSetVelocityScale", VelocityScale),
        exposure_multiplier: function!(c"xessSetExposureMultiplier", ExposureMultiplier),
    };
    let mut version = [0u16; 4];
    // SAFETY: SDK version output has four u16 fields.
    check("version query", unsafe { (api.version)(&mut version) })?;
    let context = OwnedContext::create(api)?;
    Ok(Runtime {
        api,
        probe: context,
        contexts: HashMap::new(),
        version: format!("{}.{}.{}", version[0], version[1], version[2]),
        _module: module,
    })
}

impl Worker {
    fn start() -> Result<Self, String> {
        let (jobs, queue) = channel::<Job>();
        let (initialize, ready) = channel();
        std::thread::Builder::new().name("XeSS-SR".into()).spawn(move || {
            match load() {
                Ok(mut runtime) => {
                    if initialize.send(Ok(runtime.version.clone())).is_ok() {
                        for job in queue {
                            job(&mut runtime);
                        }
                    }
                }
                Err(why) => {
                    let _ = initialize.send(Err(why));
                }
            }
        }).map_err(|e| e.to_string())?;
        let version = ready.recv().map_err(|e| e.to_string())??;
        Ok(Self { jobs, version, size: Mutex::new(None) })
    }

    fn call<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Runtime) -> T + Send + 'static,
    ) -> Result<T, String> {
        let (send, receive) = channel();
        self.jobs.send(Box::new(move |runtime| {
            let _ = send.send(job(runtime));
        })).map_err(|_| "XeSS worker stopped".to_owned())?;
        receive.recv().map_err(|_| "XeSS worker stopped".to_owned())
    }
}

pub fn prepare() -> Result<String, String> {
    WORKER.get_or_init(Worker::start).as_ref()
        .map(|r| format!("XeSS-SR {} (xess/libxess.dll)", r.version))
        .map_err(Clone::clone)
}

pub(crate) fn ready() -> bool {
    FAILED.get().is_none() && worker().is_some()
}

pub(crate) fn version() -> Option<&'static str> {
    worker().map(|r| r.version.as_str())
}

pub(crate) fn failed() -> bool {
    FAILED.get().is_some()
}

pub(crate) fn refuse(why: String) {
    dlss::missing(dlss::XESS, &why);
    if FAILED.set(why.clone()).is_ok() {
        tracing::warn!(%why, "XeSS: unavailable for the rest of the run; selecting a fallback");
    }
}

fn worker() -> Option<&'static Worker> {
    WORKER.get()?.as_ref().ok()
}

fn quality(scale: f32) -> i32 {
    match scale {
        s if s >= 0.9 => QUALITY_AA,
        s if s >= 0.72 => QUALITY_ULTRA_PLUS,
        s if s >= 0.62 => QUALITY_QUALITY,
        s if s >= 0.54 => QUALITY_BALANCED,
        s if s >= 0.42 => QUALITY_PERFORMANCE,
        _ => QUALITY_ULTRA_PERFORMANCE,
    }
}

fn grid_size(optimal: [u32; 2], min: [u32; 2], max: [u32; 2]) -> Option<[u32; 2]> {
    let axis = |i: usize| {
        let lo = min[i].max(16).div_ceil(16);
        let hi = max[i] / 16;
        (lo <= hi).then(|| ((optimal[i].saturating_add(8) / 16).clamp(lo, hi)) * 16)
    };
    Some([axis(0)?, axis(1)?])
}

pub fn render_size(output: [u32; 2], scale: f32) -> Option<[u32; 2]> {
    if !ready() {
        return None;
    }
    let worker = worker()?;
    let key = (output, quality(scale));
    let mut last = worker.size.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((cached, size)) = *last
        && cached == key
    {
        return size;
    }
    let size = worker.call(move |runtime| {
        let (mut optimal, mut min, mut max) = ([0; 2], [0; 2], [0; 2]);
        // SAFETY: the probe context and the output pointers belong to this call.
        let result = unsafe {
            (runtime.api.input_size)(runtime.probe.raw(), &output, key.1, &mut optimal, &mut min, &mut max)
        };
        (result >= 0).then(|| grid_size(optimal, min, max)).flatten()
    }).ok().flatten();
    *last = Some((key, size));
    size
}

pub(crate) struct Context {
    handle: usize,
    output: [u32; 2],
    hdr: bool,
}

impl Drop for Context {
    fn drop(&mut self) {
        let handle = self.handle;
        if let Some(worker) = worker() {
            // Lists hold a share until retirement. Destroy the handle on the SDK thread.
            let _ = worker.jobs.send(Box::new(move |runtime| {
                runtime.contexts.remove(&handle);
            }));
        }
    }
}

pub(crate) fn create(flags: u32, output: [u32; 2], scale: f32) -> Result<Arc<Context>, String> {
    let worker = worker().ok_or("the runtime was not loaded")?;
    render_size(output, scale).ok_or("the SDK has no input size on the title's render grid")?;
    let hdr = flags & dlss::FFX_HDR != 0;
    let flag = |title: u32, xess: u32| if flags & title != 0 { xess } else { 0 };
    let init_flags = flag(dlss::FFX_DISPLAY_RESOLUTION_MV, HIGH_RES_MV)
        | flag(dlss::FFX_DEPTH_INVERTED, INVERTED_DEPTH)
        | flag(dlss::FFX_MV_JITTERED, JITTERED_MV)
        | if !hdr { LDR_COLOR } else { flag(dlss::FFX_AUTO_EXPOSURE, AUTO_EXPOSURE) };
    let quality = quality(scale);
    let handle = worker.call(move |runtime| {
        let context = OwnedContext::create(runtime.api)?;
        let params = InitParams {
            output,
            quality,
            flags: init_flags,
            creation_node_mask: 0,
            visible_node_mask: 0,
            buffer_heap: null_mut(),
            buffer_heap_offset: 0,
            texture_heap: null_mut(),
            texture_heap_offset: 0,
            pipeline_library: null_mut(),
        };
        // SAFETY: the context was created on this thread and is initialized once.
        check("initialization", unsafe { (runtime.api.init)(context.raw(), &params) })?;
        let handle = context.handle;
        runtime.contexts.insert(handle, context);
        Ok::<_, String>(handle)
    })??;
    tracing::info!(sdk = %worker.version, ?output, quality, flags = init_flags, "XeSS: SR context made");
    Ok(Arc::new(Context { handle, output, hdr }))
}

pub(crate) fn dispatch(ctx: &Arc<Context>, flags: u32, title: DispatchUpscale, title_list: This) -> u32 {
    let Some(worker) = worker() else { return ffx::ERROR };
    if title.upscale != ctx.output {
        refuse(format!("output {:?} does not match context {:?}", title.upscale, ctx.output));
        return ffx::ERROR;
    }
    let mut result = ffx::ERROR;
    crate::list::with_state(title_list, |list, state| {
        let indices = [0, 1, 2, 6];
        let mut resources = [0usize; 4];
        let mut moved = [(0usize, 0u32, 0u32); 4];
        let mut moves = 0;
        for (slot, &i) in indices.iter().enumerate() {
            let resource = title.resources[i];
            let named = resource.resource as This;
            let host = if i == 6 { dlss::output_resource(list, named) } else { dlss::input_resource(list, named) };
            let Some(host) = host else { return };
            resources[slot] = host.as_raw() as usize;
            let need = if i == 6 { ffx::STATE_UNORDERED_ACCESS } else { ffx::STATE_COMPUTE_READ };
            if resource.state & need == 0 {
                moved[moves] = (named as usize, legacy_state(resource.state), legacy_state(need));
                moves += 1;
            }
        }
        let pre_exposure = title.pre_exposure;
        let exposure = if ctx.hdr && pre_exposure.is_finite() && pre_exposure > 0.0 {
            pre_exposure.recip()
        } else {
            1.0
        };
        let handle = ctx.handle;
        let command_list = list.list.as_raw() as usize;
        let jitter = title.jitter;
        let input_size = title.render;
        let velocity_scale = title.vectors_scale;
        let reset_history = u32::from(title.reset != 0);
        for &(resource, from, to) in &moved[..moves] {
            crate::barriers::title_transition(list, resource, u32::MAX, from, to);
        }
        crate::cardzones::own(list, CARD_UPSCALING);
        let execute = worker.call(move |runtime| {
            let context = runtime.contexts.get(&handle).ok_or("XeSS context was retired")?;
            let handle = context.raw();
            let [color, depth, velocity, output] = resources.map(|r| r as *mut c_void);
            let params = ExecuteParams {
                color,
                velocity,
                depth,
                exposure: null_mut(),
                responsive_mask: null_mut(),
                output,
                jitter,
                exposure_scale: 1.0,
                reset_history,
                input_size,
                color_base: [0; 2],
                velocity_base: [0; 2],
                depth_base: [0; 2],
                responsive_mask_base: [0; 2],
                reserved: [0; 2],
                output_base: [0; 2],
                descriptor_heap: null_mut(),
                descriptor_heap_offset: 0,
            };
            // SAFETY: the waiting caller keeps the list and resources live and does
            // not record anything else on the list until Execute returns.
            unsafe {
                check("velocity scale", (runtime.api.velocity_scale)(handle, velocity_scale[0], velocity_scale[1]))?;
                check("exposure multiplier", (runtime.api.exposure_multiplier)(handle, exposure))?;
                check("dispatch", (runtime.api.execute)(handle, command_list as *mut c_void, &params))
            }
        }).and_then(|result| result);
        state.after_foreign(list);
        for &(resource, from, to) in &moved[..moves] {
            crate::barriers::title_transition(list, resource, u32::MAX, to, from);
        }
        list.hold(Box::new(ctx.clone()));
        crate::cardzones::own(list, crate::cardzones::AFTER_UPSCALER);
        if let Err(why) = execute {
            refuse(why);
            return;
        }
        crate::overlay::perf::set_upscaler("XeSS", version(), title.render, title.upscale);
        crate::dlssfg::dispatched(list, title_list, &title.frame_generation_inputs(flags));
        result = ffx::OK;
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_xess_presets_for_existing_modes() {
        assert_eq!([1.0, 0.77, 2.0 / 3.0, 0.58, 0.5, 1.0 / 3.0].map(quality), [106, 105, 103, 102, 101, 100]);
    }

    #[test]
    fn grid_alignment_stays_inside_sdk_range() {
        assert_eq!(grid_size([1505, 849], [1505, 848], [2560, 1440]), Some([1520, 848]));
        assert_eq!(grid_size([1505, 849], [1490, 840], [1520, 863]), Some([1504, 848]));
        assert_eq!(grid_size([1505, 849], [1505, 848], [1519, 863]), None);
    }
}
