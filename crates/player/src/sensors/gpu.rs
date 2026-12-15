use super::{Reader, Readings};

/// One GPU sample. A field the GPU does not report is `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuSample {
    /// Percent.
    pub usage: Option<f64>,
    /// Degrees Celsius (edge).
    pub temperature: Option<f64>,
    /// Watts.
    pub power: Option<f64>,
}

/// A GPU's current metrics. The real one is AMD ADLX.
pub trait GpuMetrics {
    fn sample(&mut self) -> Option<GpuSample>;
}

/// GPU temperature, load and power.
pub struct GpuSensors<G: GpuMetrics> {
    gpu: G,
}

impl<G: GpuMetrics> GpuSensors<G> {
    pub fn new(gpu: G) -> Self {
        Self { gpu }
    }
}

impl<G: GpuMetrics> Reader for GpuSensors<G> {
    fn sample(&mut self, out: &mut Readings) {
        let Some(s) = self.gpu.sample() else { return };
        for (source, value) in [
            ("graphics_utilization", s.usage),
            ("graphics_temperature", s.temperature),
            ("graphics_powerDraw", s.power),
        ] {
            if let Some(value) = value {
                out.insert(source, value);
            }
        }
    }
}

#[cfg(windows)]
pub use adlx::open as open_adlx;

#[cfg(windows)]
mod adlx {
    //! AMD ADLX through its C vtables (`amdadlx64.dll`, shipped with the
    //! Radeon driver). Slot numbers count from the top of each interface's
    //! vtable in the ADLX SDK headers.
    //!
    //! ADLX runs one session per process, and starting it again after
    //! `ADLXTerminate` corrupts the heap (#43). So the first [`open`] starts
    //! the session for the life of the process, and every later one shares it.

    use std::ffi::c_void;
    use std::sync::{Mutex, OnceLock};

    use super::{GpuMetrics, GpuSample};
    use crate::sensors::dll::Dll;

    const ADLX_OK: i32 = 0;
    const GPUTYPE_DISCRETE: i32 = 2;

    // IADLXInterface: Acquire 0, Release 1, QueryInterface 2.
    const RELEASE: usize = 1;
    // IADLXSystem has no ref counting: GetGPUs 1, GetPerformanceMonitoringServices 9.
    const SYSTEM_GET_GPUS: usize = 1;
    const SYSTEM_GET_PERF: usize = 9;
    // IADLXGPUList: Size 3, At_GPUList 11.
    const LIST_SIZE: usize = 3;
    const LIST_AT: usize = 11;
    // IADLXGPU: Type 5.
    const GPU_TYPE: usize = 5;
    // IADLXPerformanceMonitoringServices: GetCurrentGPUMetrics 18.
    const PERF_CURRENT_GPU_METRICS: usize = 18;
    // IADLXGPUMetrics: GPUUsage 4, GPUTemperature 7, GPUPower 9, GPUTotalBoardPower 10.
    const METRICS_USAGE: usize = 4;
    const METRICS_TEMPERATURE: usize = 7;
    const METRICS_POWER: usize = 9;
    const METRICS_BOARD_POWER: usize = 10;

    type Call1 = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;

    /// The function in slot `index` of `object`'s vtable.
    ///
    /// # Safety
    /// `object` must be a live ADLX interface and `index` a slot of it.
    unsafe fn slot(object: *mut c_void, index: usize) -> *const c_void {
        let vtable = *(object as *const *const *const c_void);
        *vtable.add(index)
    }

    unsafe fn release(object: *mut c_void) {
        let f: unsafe extern "system" fn(*mut c_void) -> i32 =
            std::mem::transmute(slot(object, RELEASE));
        f(object);
    }

    /// The process's ADLX session, never ended.
    struct Adlx {
        _dll: Dll,
        perf: *mut c_void,
        gpu: *mut c_void,
    }

    // SAFETY: the session is only reached through its mutex, so no two
    // threads call ADLX at once. ADLX objects are not tied to the thread that
    // made them: the app's engine tests sample one session from each engine's
    // own thread.
    unsafe impl Send for Adlx {}

    static SESSION: OnceLock<Result<Mutex<Adlx>, String>> = OnceLock::new();

    /// The GPU's metrics, read through the process's ADLX session.
    pub struct SharedAdlx(&'static Mutex<Adlx>);

    /// Starts the ADLX session on first use; a failure is the same for the
    /// life of the process.
    pub fn open() -> Result<SharedAdlx, String> {
        match SESSION.get_or_init(|| start().map(Mutex::new)) {
            Ok(session) => Ok(SharedAdlx(session)),
            Err(why) => Err(why.clone()),
        }
    }

    fn start() -> Result<Adlx, String> {
        let path = crate::sysdirs::system32().join("amdadlx64.dll");
        let dll = Dll::load(&path.to_string_lossy())
            .ok_or("no AMD Radeon driver (amdadlx64.dll) on this PC")?;
        let query = dll
            .symbol("ADLXQueryFullVersion")
            .ok_or("amdadlx64.dll has no ADLXQueryFullVersion")?;
        let init = dll
            .symbol("ADLXInitialize")
            .ok_or("amdadlx64.dll has no ADLXInitialize")?;
        let terminate = dll
            .symbol("ADLXTerminate")
            .ok_or("amdadlx64.dll has no ADLXTerminate")?;
        // SAFETY: the signatures are those of the ADLX SDK (ADLX.h); every
        // interface pointer comes from ADLX and is used with its own vtable.
        unsafe {
            let query: unsafe extern "system" fn(*mut u64) -> i32 = std::mem::transmute(query);
            let init: unsafe extern "system" fn(u64, *mut *mut c_void) -> i32 =
                std::mem::transmute(init);
            let terminate: unsafe extern "system" fn() -> i32 = std::mem::transmute(terminate);
            let mut version = 0u64;
            if query(&mut version) != ADLX_OK {
                return Err("ADLX would not report its version".into());
            }
            let mut system = std::ptr::null_mut();
            if init(version, &mut system) != ADLX_OK {
                return Err("ADLX did not start (is an AMD GPU installed?)".into());
            }
            let call = |object, index| -> Call1 { std::mem::transmute(slot(object, index)) };

            let mut list = std::ptr::null_mut();
            if call(system, SYSTEM_GET_GPUS)(system, &mut list) != ADLX_OK || list.is_null() {
                terminate();
                return Err("ADLX lists no GPUs".into());
            }
            let size: unsafe extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(slot(list, LIST_SIZE));
            let at: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(slot(list, LIST_AT));
            let mut chosen: *mut c_void = std::ptr::null_mut();
            for i in 0..size(list) {
                let mut gpu = std::ptr::null_mut();
                if at(list, i, &mut gpu) != ADLX_OK || gpu.is_null() {
                    continue;
                }
                let mut kind = 0i32;
                let ty: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
                    std::mem::transmute(slot(gpu, GPU_TYPE));
                let discrete = ty(gpu, &mut kind) == ADLX_OK && kind == GPUTYPE_DISCRETE;
                if chosen.is_null() || discrete {
                    if !chosen.is_null() {
                        release(chosen);
                    }
                    chosen = gpu;
                } else {
                    release(gpu);
                }
                if discrete {
                    break;
                }
            }
            release(list);
            if chosen.is_null() {
                terminate();
                return Err("ADLX lists no GPUs".into());
            }
            let mut perf = std::ptr::null_mut();
            if call(system, SYSTEM_GET_PERF)(system, &mut perf) != ADLX_OK || perf.is_null() {
                release(chosen);
                terminate();
                return Err("ADLX has no performance monitoring on this GPU".into());
            }
            Ok(Adlx {
                _dll: dll,
                perf,
                gpu: chosen,
            })
        }
    }

    impl GpuMetrics for SharedAdlx {
        fn sample(&mut self) -> Option<GpuSample> {
            self.0.lock().unwrap().sample()
        }
    }

    impl Adlx {
        fn sample(&self) -> Option<GpuSample> {
            // SAFETY: `perf` and `gpu` are live interfaces from `open`; the
            // metrics object is released before returning.
            unsafe {
                let get: unsafe extern "system" fn(
                    *mut c_void,
                    *mut c_void,
                    *mut *mut c_void,
                ) -> i32 = std::mem::transmute(slot(self.perf, PERF_CURRENT_GPU_METRICS));
                let mut metrics = std::ptr::null_mut();
                if get(self.perf, self.gpu, &mut metrics) != ADLX_OK || metrics.is_null() {
                    return None;
                }
                let double = |index: usize| -> Option<f64> {
                    let f: unsafe extern "system" fn(*mut c_void, *mut f64) -> i32 =
                        std::mem::transmute(slot(metrics, index));
                    let mut value = 0.0;
                    (f(metrics, &mut value) == ADLX_OK).then_some(value)
                };
                let sample = GpuSample {
                    usage: double(METRICS_USAGE),
                    temperature: double(METRICS_TEMPERATURE),
                    power: double(METRICS_BOARD_POWER).or_else(|| double(METRICS_POWER)),
                };
                release(metrics);
                Some(sample)
            }
        }
    }
}
