//! (28/11) ADLX: AMD's official API for GPU tuning (`amdadlx64.dll`, installed
//! with the driver). Only what Adrenalin's Performance › Tuning page shows:
//! manual GPU frequency and voltage, power limit, VRAM, and the fan curve
//! with Zero RPM.
//!
//! ADLX is a C++ SDK with a C binding: every object is a pointer to a table
//! of functions (`pVtbl`). The slot numbers below come from the public
//! headers (`SDK/Include/*.h`, the `...Vtbl` structs of the C binding) and
//! never change for an interface: AMD adds new interfaces instead
//! (`IADLXManualFanTuning1`, …). Every object we get is released.
//!
//! This code runs in a child process (`gpu_tuning::helper_main`): a driver
//! that misbehaves can only bring that process down, never SimFleet.

use std::ffi::{c_char, c_void, CStr};

use libloading::Library;

use super::gpu_tuning::{FanPoint, Fan, Gfx, GpuState, Power, Range, Vram};

pub(crate) type Obj = *mut c_void;

pub const OK: i32 = 0;
/// `ADLX_SUCCEEDED`: OK, ALREADY_ENABLED or ALREADY_INITIALIZED.
pub fn succeeded(r: i32) -> bool {
    (0..=2).contains(&r)
}

/// Our own code (not ADLX's) for "this GPU does not offer that interface".
pub const NOT_AVAILABLE: i32 = -1;
pub const UNKNOWN_SETTING: i32 = -2;

/// `ADLX_IntRange`.
#[repr(C)]
#[derive(Default, Clone, Copy, Debug)]
struct IntRange {
    min: i32,
    max: i32,
    step: i32,
}

impl From<IntRange> for Range {
    fn from(r: IntRange) -> Self {
        Range { min: r.min, max: r.max, step: r.step }
    }
}

/// Slots of the vtables used (C binding).
mod slot {
    // IADLXInterface (every interface starts with these three).
    pub const RELEASE: usize = 1;
    pub const QUERY_INTERFACE: usize = 2;

    // IADLXSystem (it has no Acquire/Release: it is a singleton).
    pub const SYS_GET_GPUS: usize = 1;
    pub const SYS_GET_GPU_TUNING_SERVICES: usize = 8;

    // IADLXGPUList / IADLXManualFanTuningStateList.
    pub const LIST_SIZE: usize = 3;
    pub const LIST_AT: usize = 11;

    // IADLXGPU.
    pub const GPU_TYPE: usize = 5;
    pub const GPU_NAME: usize = 7;
    pub const GPU_DEVICE_ID: usize = 14;
    pub const GPU_REVISION_ID: usize = 15;
    pub const GPU_SUBSYSTEM_ID: usize = 16;
    pub const GPU_SUBSYSTEM_VENDOR_ID: usize = 17;

    // IADLXGPUTuningServices.
    pub const TS_IS_AT_FACTORY: usize = 4;
    pub const TS_SUPPORTS_AUTO: usize = 6;
    pub const TS_SUPPORTS_PRESET: usize = 7;
    pub const TS_SUPPORTS_GFX: usize = 8;
    pub const TS_SUPPORTS_VRAM: usize = 9;
    pub const TS_SUPPORTS_FAN: usize = 10;
    pub const TS_SUPPORTS_POWER: usize = 11;
    pub const TS_GET_AUTO: usize = 12;
    pub const TS_GET_PRESET: usize = 13;
    pub const TS_GET_GFX: usize = 14;
    pub const TS_GET_VRAM: usize = 15;
    pub const TS_GET_FAN: usize = 16;
    pub const TS_GET_POWER: usize = 17;

    // IADLXGPUAutoTuning: IsCurrentUndervoltGPU, IsCurrentOverclockGPU, IsCurrentOverclockVRAM.
    pub const AUTO_CURRENT: [usize; 3] = [6, 7, 8];
    // IADLXGPUPresetTuning: IsCurrentPowerSaver, Quiet, Balanced, Turbo, Rage.
    pub const PRESET_CURRENT: [usize; 5] = [8, 9, 10, 11, 12];

    // IADLXManualGraphicsTuning2.
    pub const GFX_MIN_RANGE: usize = 3;
    pub const GFX_GET_MIN: usize = 4;
    pub const GFX_SET_MIN: usize = 5;
    pub const GFX_MAX_RANGE: usize = 6;
    pub const GFX_GET_MAX: usize = 7;
    pub const GFX_SET_MAX: usize = 8;
    pub const GFX_VOLT_RANGE: usize = 9;
    pub const GFX_GET_VOLT: usize = 10;
    pub const GFX_SET_VOLT: usize = 11;

    // IADLXManualPowerTuning.
    pub const POWER_RANGE: usize = 3;
    pub const POWER_GET: usize = 4;
    pub const POWER_SET: usize = 5;
    pub const POWER_SUPPORTS_TDC: usize = 6;
    pub const POWER_TDC_RANGE: usize = 7;
    pub const POWER_GET_TDC: usize = 8;
    pub const POWER_SET_TDC: usize = 9;

    // IADLXManualVRAMTuning2.
    pub const VRAM_SUPPORTS_TIMING: usize = 3;
    pub const VRAM_GET_TIMING: usize = 5;
    pub const VRAM_SET_TIMING: usize = 6;
    pub const VRAM_MAX_RANGE: usize = 7;
    pub const VRAM_GET_MAX: usize = 8;
    pub const VRAM_SET_MAX: usize = 9;

    // IADLXManualFanTuning.
    pub const FAN_RANGES: usize = 3;
    pub const FAN_GET_STATES: usize = 4;
    pub const FAN_GET_EMPTY_STATES: usize = 5;
    pub const FAN_IS_VALID: usize = 6;
    pub const FAN_SET_STATES: usize = 7;
    pub const FAN_SUPPORTS_ZERO_RPM: usize = 8;
    pub const FAN_GET_ZERO_RPM: usize = 9;
    pub const FAN_SET_ZERO_RPM: usize = 10;

    // IADLXManualFanTuningState.
    pub const STATE_GET_SPEED: usize = 3;
    pub const STATE_SET_SPEED: usize = 4;
    pub const STATE_GET_TEMP: usize = 5;
    pub const STATE_SET_TEMP: usize = 6;
}

const IID_AUTO: &str = "IADLXGPUAutoTuning";
const IID_PRESET: &str = "IADLXGPUPresetTuning";
const IID_GFX2: &str = "IADLXManualGraphicsTuning2";
const IID_POWER: &str = "IADLXManualPowerTuning";
const IID_VRAM2: &str = "IADLXManualVRAMTuning2";
const IID_FAN: &str = "IADLXManualFanTuning";

const AUTO_NAMES: [&str; 3] = ["undervoltGpu", "overclockGpu", "overclockVram"];
const PRESET_NAMES: [&str; 5] = ["powerSaver", "quiet", "balanced", "turbo", "rage"];

/// Function `i` of the object's table (null if the slot is empty).
///
/// # Safety
/// `obj` must be a live ADLX object whose table has at least `i + 1` slots.
unsafe fn fnp(obj: Obj, i: usize) -> *const c_void {
    let vtbl = *(obj as *const *const *const c_void);
    *vtbl.add(i)
}

/// Calls slot `$i` of `$obj` with the given signature (the object goes first).
macro_rules! vcall {
    ($obj:expr, $i:expr, fn($($t:ty),*) -> $r:ty $(, $a:expr)*) => {{
        let o: Obj = $obj;
        let p = fnp(o, $i);
        if p.is_null() {
            NOT_AVAILABLE as $r
        } else {
            let f: unsafe extern "system" fn(Obj $(, $t)*) -> $r = std::mem::transmute(p);
            f(o $(, $a)*)
        }
    }};
}

/// An acquired ADLX object, released when it goes out of scope.
struct Ref(Obj);

impl Ref {
    fn get(&self) -> Option<Obj> {
        (!self.0.is_null()).then_some(self.0)
    }
}

impl Drop for Ref {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: an object ADLX handed us acquired; released once.
            unsafe {
                vcall!(self.0, slot::RELEASE, fn() -> i32);
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `QueryInterface` of an object (the original is released by the caller).
unsafe fn query(obj: Obj, iid: &str) -> Ref {
    let w = wide(iid);
    let mut out: Obj = std::ptr::null_mut();
    let r = vcall!(obj, slot::QUERY_INTERFACE, fn(*const u16, *mut Obj) -> i32, w.as_ptr(), &mut out);
    Ref(if succeeded(r) { out } else { std::ptr::null_mut() })
}

unsafe fn get_bool(obj: Obj, i: usize) -> Option<bool> {
    let mut v: u8 = 0;
    succeeded(vcall!(obj, i, fn(*mut u8) -> i32, &mut v)).then_some(v != 0)
}

unsafe fn get_int(obj: Obj, i: usize) -> Option<i32> {
    let mut v: i32 = 0;
    succeeded(vcall!(obj, i, fn(*mut i32) -> i32, &mut v)).then_some(v)
}

unsafe fn get_range(obj: Obj, i: usize) -> Option<Range> {
    let mut r = IntRange::default();
    succeeded(vcall!(obj, i, fn(*mut IntRange) -> i32, &mut r)).then(|| r.into())
}

unsafe fn get_str(obj: Obj, i: usize) -> String {
    let mut p: *const c_char = std::ptr::null();
    if succeeded(vcall!(obj, i, fn(*mut *const c_char) -> i32, &mut p)) && !p.is_null() {
        CStr::from_ptr(p).to_string_lossy().trim().to_string()
    } else {
        String::new()
    }
}

type QueryFullVersionFn = unsafe extern "C" fn(*mut u64) -> i32;
type InitializeFn = unsafe extern "C" fn(u64, *mut Obj) -> i32;
type Initialize2Fn = unsafe extern "C" fn(u64, *mut Obj, *mut Obj) -> i32;
pub(crate) type TerminateFn = unsafe extern "C" fn() -> i32;

/// An open ADLX session. Everything is released and ADLX terminated on drop.
pub struct Adlx {
    gpus: Vec<Ref>,
    tuning: Ref,
    terminate: Option<TerminateFn>,
    pub version: String,
    // Last: the library is unloaded after everything else is released.
    _lib: Option<Library>,
}

impl Drop for Adlx {
    fn drop(&mut self) {
        self.gpus.clear();
        self.tuning = Ref(std::ptr::null_mut());
        if let Some(t) = self.terminate.take() {
            // SAFETY: every object was released above.
            unsafe {
                t();
            }
        }
    }
}

/// The DLL from System32 first (where the driver installs it), not from
/// whatever folder happens to be first in the search order.
fn load_library() -> Result<Library, String> {
    #[cfg(windows)]
    {
        if let Some(root) = std::env::var_os("SystemRoot") {
            let p = std::path::PathBuf::from(root).join("System32").join("amdadlx64.dll");
            if p.is_file() {
                // SAFETY: AMD's own DLL; its initialisers only set up ADLX.
                return unsafe { Library::new(&p) }.map_err(|e| e.to_string());
            }
        }
        Err(crate::tr!("adr.gpu.noDll"))
    }
    #[cfg(not(windows))]
    {
        Err("ADLX only exists on Windows".into())
    }
}

impl Adlx {
    pub fn open() -> Result<Adlx, String> {
        let lib = load_library()?;
        Self::open_with(lib)
    }

    pub(crate) fn open_with(lib: Library) -> Result<Adlx, String> {
        // SAFETY: symbols of the ADLX C binding with their documented signatures.
        unsafe {
            let version_fn = *lib
                .get::<QueryFullVersionFn>(b"ADLXQueryFullVersion\0")
                .map_err(|_| "ADLXQueryFullVersion".to_string())?;
            let init2 = lib.get::<Initialize2Fn>(b"ADLXInitialize2\0").ok().map(|s| *s);
            let init = lib.get::<InitializeFn>(b"ADLXInitialize\0").ok().map(|s| *s);
            let terminate = *lib.get::<TerminateFn>(b"ADLXTerminate\0").map_err(|_| "ADLXTerminate".to_string())?;

            let mut full: u64 = 0;
            let r = version_fn(&mut full);
            if !succeeded(r) {
                return Err(format!("ADLXQueryFullVersion: {}", code_text(r)));
            }
            let version = format!("{}.{}.{}.{}", full >> 48, (full >> 32) & 0xFFFF, (full >> 16) & 0xFFFF, full & 0xFFFF);
            // We ask for the version the DLL itself has: the slots we use exist in all of them.
            let mut sys: Obj = std::ptr::null_mut();
            let r = if let Some(f) = init2 {
                let mut mapping: Obj = std::ptr::null_mut();
                f(full, &mut sys, &mut mapping)
            } else if let Some(f) = init {
                f(full, &mut sys)
            } else {
                return Err("ADLXInitialize".into());
            };
            if !succeeded(r) || sys.is_null() {
                return Err(code_text(r));
            }
            Self::from_system(sys, Some(terminate), version, Some(lib))
        }
    }

    /// The session from an initialised `IADLXSystem`.
    ///
    /// # Safety
    /// `sys` must be a live `IADLXSystem` (or a faithful fake in tests).
    pub(crate) unsafe fn from_system(
        sys: Obj,
        terminate: Option<TerminateFn>,
        version: String,
        lib: Option<Library>,
    ) -> Result<Adlx, String> {
        let mut adlx = Adlx { gpus: Vec::new(), tuning: Ref(std::ptr::null_mut()), terminate, version, _lib: lib };
        let mut tuning: Obj = std::ptr::null_mut();
        let r = vcall!(sys, slot::SYS_GET_GPU_TUNING_SERVICES, fn(*mut Obj) -> i32, &mut tuning);
        if !succeeded(r) || tuning.is_null() {
            return Err(format!("GetGPUTuningServices: {}", code_text(r)));
        }
        adlx.tuning = Ref(tuning);
        let mut list: Obj = std::ptr::null_mut();
        let r = vcall!(sys, slot::SYS_GET_GPUS, fn(*mut Obj) -> i32, &mut list);
        if !succeeded(r) || list.is_null() {
            return Err(format!("GetGPUs: {}", code_text(r)));
        }
        let list = Ref(list);
        let n = vcall!(list.0, slot::LIST_SIZE, fn() -> u32);
        for i in 0..n.min(16) {
            let mut g: Obj = std::ptr::null_mut();
            if succeeded(vcall!(list.0, slot::LIST_AT, fn(u32, *mut Obj) -> i32, i, &mut g)) && !g.is_null() {
                adlx.gpus.push(Ref(g));
            }
        }
        Ok(adlx)
    }

    fn gpu(&self, i: usize) -> Option<Obj> {
        self.gpus.get(i).and_then(Ref::get)
    }

    unsafe fn supports(&self, gpu: Obj, s: usize) -> bool {
        let mut v: u8 = 0;
        succeeded(vcall!(self.tuning.0, s, fn(Obj, *mut u8) -> i32, gpu, &mut v)) && v != 0
    }

    /// The interface `iid` from the tuning service's getter `s`.
    unsafe fn interface(&self, gpu: Obj, s: usize, iid: &str) -> Ref {
        let mut ifc: Obj = std::ptr::null_mut();
        if !succeeded(vcall!(self.tuning.0, s, fn(Obj, *mut Obj) -> i32, gpu, &mut ifc)) || ifc.is_null() {
            return Ref(std::ptr::null_mut());
        }
        let ifc = Ref(ifc);
        query(ifc.0, iid)
    }

    pub fn read_all(&self) -> Vec<GpuState> {
        (0..self.gpus.len()).filter_map(|i| self.read(i)).collect()
    }

    pub fn read(&self, i: usize) -> Option<GpuState> {
        let g = self.gpu(i)?;
        // SAFETY: live objects of this session; slots from the ADLX headers.
        unsafe {
            let mut s = GpuState {
                index: i as u32,
                name: get_str(g, slot::GPU_NAME),
                device_id: get_str(g, slot::GPU_DEVICE_ID),
                revision_id: get_str(g, slot::GPU_REVISION_ID),
                sub_system_id: get_str(g, slot::GPU_SUBSYSTEM_ID),
                sub_system_vendor_id: get_str(g, slot::GPU_SUBSYSTEM_VENDOR_ID),
                discrete: get_int(g, slot::GPU_TYPE) == Some(2),
                ..Default::default()
            };
            let mut at_factory: u8 = 0;
            if succeeded(vcall!(self.tuning.0, slot::TS_IS_AT_FACTORY, fn(Obj, *mut u8) -> i32, g, &mut at_factory)) {
                s.at_factory = Some(at_factory != 0);
            }
            if self.supports(g, slot::TS_SUPPORTS_AUTO) {
                if let Some(a) = self.interface(g, slot::TS_GET_AUTO, IID_AUTO).get() {
                    s.auto_tuning = slot::AUTO_CURRENT
                        .iter()
                        .zip(AUTO_NAMES)
                        .find(|(k, _)| get_bool(a, **k) == Some(true))
                        .map(|(_, n)| n.to_string());
                }
            }
            if self.supports(g, slot::TS_SUPPORTS_PRESET) {
                if let Some(p) = self.interface(g, slot::TS_GET_PRESET, IID_PRESET).get() {
                    s.preset = slot::PRESET_CURRENT
                        .iter()
                        .zip(PRESET_NAMES)
                        .find(|(k, _)| get_bool(p, **k) == Some(true))
                        .map(|(_, n)| n.to_string());
                }
            }
            if self.supports(g, slot::TS_SUPPORTS_GFX) {
                let x = self.interface(g, slot::TS_GET_GFX, IID_GFX2);
                if let Some(x) = x.get() {
                    if let (Some(min), Some(max), Some(voltage)) =
                        (get_int(x, slot::GFX_GET_MIN), get_int(x, slot::GFX_GET_MAX), get_int(x, slot::GFX_GET_VOLT))
                    {
                        s.gfx = Some(Gfx {
                            min,
                            max,
                            voltage,
                            min_range: get_range(x, slot::GFX_MIN_RANGE),
                            max_range: get_range(x, slot::GFX_MAX_RANGE),
                            voltage_range: get_range(x, slot::GFX_VOLT_RANGE),
                        });
                    }
                }
            }
            if self.supports(g, slot::TS_SUPPORTS_POWER) {
                let x = self.interface(g, slot::TS_GET_POWER, IID_POWER);
                if let Some(x) = x.get() {
                    if let Some(limit) = get_int(x, slot::POWER_GET) {
                        let tdc = (get_bool(x, slot::POWER_SUPPORTS_TDC) == Some(true))
                            .then(|| get_int(x, slot::POWER_GET_TDC))
                            .flatten();
                        s.power = Some(Power {
                            limit,
                            range: get_range(x, slot::POWER_RANGE),
                            tdc,
                            tdc_range: tdc.and_then(|_| get_range(x, slot::POWER_TDC_RANGE)),
                        });
                    }
                }
            }
            if self.supports(g, slot::TS_SUPPORTS_VRAM) {
                let x = self.interface(g, slot::TS_GET_VRAM, IID_VRAM2);
                if let Some(x) = x.get() {
                    if let Some(max) = get_int(x, slot::VRAM_GET_MAX) {
                        let timing = (get_bool(x, slot::VRAM_SUPPORTS_TIMING) == Some(true))
                            .then(|| get_int(x, slot::VRAM_GET_TIMING))
                            .flatten();
                        s.vram = Some(Vram { max, range: get_range(x, slot::VRAM_MAX_RANGE), timing });
                    }
                }
            }
            if self.supports(g, slot::TS_SUPPORTS_FAN) {
                let x = self.interface(g, slot::TS_GET_FAN, IID_FAN);
                if let Some(x) = x.get() {
                    let mut speed = IntRange::default();
                    let mut temp = IntRange::default();
                    let ranges = succeeded(vcall!(x, slot::FAN_RANGES, fn(*mut IntRange, *mut IntRange) -> i32, &mut speed, &mut temp));
                    let mut list: Obj = std::ptr::null_mut();
                    if succeeded(vcall!(x, slot::FAN_GET_STATES, fn(*mut Obj) -> i32, &mut list)) && !list.is_null() {
                        let list = Ref(list);
                        let points = read_points(list.0);
                        if let Some(points) = points {
                            let zero_rpm = (get_bool(x, slot::FAN_SUPPORTS_ZERO_RPM) == Some(true))
                                .then(|| get_bool(x, slot::FAN_GET_ZERO_RPM))
                                .flatten();
                            s.fan = Some(Fan {
                                points,
                                speed_range: ranges.then(|| speed.into()),
                                temp_range: ranges.then(|| temp.into()),
                                zero_rpm,
                            });
                        }
                    }
                }
            }
            Some(s)
        }
    }

    /// Sets one value. Returns the ADLX code (or `NOT_AVAILABLE` / `UNKNOWN_SETTING`).
    pub fn set(&self, i: usize, what: &str, value: i32) -> i32 {
        let Some(g) = self.gpu(i) else { return NOT_AVAILABLE };
        let (getter, iid, s) = match what {
            "gfxMin" => (slot::TS_GET_GFX, IID_GFX2, slot::GFX_SET_MIN),
            "gfxMax" => (slot::TS_GET_GFX, IID_GFX2, slot::GFX_SET_MAX),
            "gfxVoltage" => (slot::TS_GET_GFX, IID_GFX2, slot::GFX_SET_VOLT),
            "powerLimit" => (slot::TS_GET_POWER, IID_POWER, slot::POWER_SET),
            "tdcLimit" => (slot::TS_GET_POWER, IID_POWER, slot::POWER_SET_TDC),
            "vramMax" => (slot::TS_GET_VRAM, IID_VRAM2, slot::VRAM_SET_MAX),
            "vramTiming" => (slot::TS_GET_VRAM, IID_VRAM2, slot::VRAM_SET_TIMING),
            "zeroRpm" => (slot::TS_GET_FAN, IID_FAN, slot::FAN_SET_ZERO_RPM),
            _ => return UNKNOWN_SETTING,
        };
        // SAFETY: live objects of this session; slots from the ADLX headers.
        unsafe {
            let x = self.interface(g, getter, iid);
            let Some(x) = x.get() else { return NOT_AVAILABLE };
            if what == "zeroRpm" {
                vcall!(x, s, fn(u8) -> i32, (value != 0) as u8)
            } else {
                vcall!(x, s, fn(i32) -> i32, value)
            }
        }
    }

    /// Sets the whole fan curve. Returns (code, index of the invalid point or -1).
    pub fn set_curve(&self, i: usize, points: &[FanPoint]) -> (i32, i32) {
        let Some(g) = self.gpu(i) else { return (NOT_AVAILABLE, -1) };
        // SAFETY: live objects of this session; slots from the ADLX headers.
        unsafe {
            let fan = self.interface(g, slot::TS_GET_FAN, IID_FAN);
            let Some(fan) = fan.get() else { return (NOT_AVAILABLE, -1) };
            let mut list: Obj = std::ptr::null_mut();
            let r = vcall!(fan, slot::FAN_GET_EMPTY_STATES, fn(*mut Obj) -> i32, &mut list);
            if !succeeded(r) || list.is_null() {
                return (r, -1);
            }
            let list = Ref(list);
            let n = vcall!(list.0, slot::LIST_SIZE, fn() -> u32) as usize;
            if n != points.len() {
                return (super::gpu_tuning::CURVE_SIZE_CHANGED, -1);
            }
            for (k, p) in points.iter().enumerate() {
                let mut st: Obj = std::ptr::null_mut();
                let r = vcall!(list.0, slot::LIST_AT, fn(u32, *mut Obj) -> i32, k as u32, &mut st);
                if !succeeded(r) || st.is_null() {
                    return (r, k as i32);
                }
                let st = Ref(st);
                let a = vcall!(st.0, slot::STATE_SET_SPEED, fn(i32) -> i32, p.speed);
                let b = vcall!(st.0, slot::STATE_SET_TEMP, fn(i32) -> i32, p.temp);
                if !succeeded(a) || !succeeded(b) {
                    return (if succeeded(a) { b } else { a }, k as i32);
                }
            }
            let mut bad: i32 = -1;
            let r = vcall!(fan, slot::FAN_IS_VALID, fn(Obj, *mut i32) -> i32, list.0, &mut bad);
            if !succeeded(r) {
                return (r, bad);
            }
            (vcall!(fan, slot::FAN_SET_STATES, fn(Obj) -> i32, list.0), -1)
        }
    }
}

/// The points of a fan state list (`None` if one cannot be read).
unsafe fn read_points(list: Obj) -> Option<Vec<FanPoint>> {
    let n = vcall!(list, slot::LIST_SIZE, fn() -> u32);
    let mut out = Vec::new();
    for k in 0..n.min(32) {
        let mut st: Obj = std::ptr::null_mut();
        if !succeeded(vcall!(list, slot::LIST_AT, fn(u32, *mut Obj) -> i32, k, &mut st)) || st.is_null() {
            return None;
        }
        let st = Ref(st);
        out.push(FanPoint { temp: get_int(st.0, slot::STATE_GET_TEMP)?, speed: get_int(st.0, slot::STATE_GET_SPEED)? });
    }
    Some(out)
}

/// ADLX result codes, in the app's language.
pub fn code_text(c: i32) -> String {
    let key = match c {
        0 => "adr.gpu.code.ok",
        3 => "adr.gpu.code.fail",
        4 => "adr.gpu.code.invalidArgs",
        5 => "adr.gpu.code.badVersion",
        6 => "adr.gpu.code.unknownInterface",
        7 => "adr.gpu.code.terminated",
        8 => "adr.gpu.code.adlInit",
        12 => "adr.gpu.code.notSupported",
        13 => "adr.gpu.code.pending",
        14 => "adr.gpu.code.inactive",
        15 => "adr.gpu.code.inUse",
        16 => "adr.gpu.code.timeout",
        17 => "adr.gpu.code.notActive",
        18 => "adr.gpu.code.resetNeeded",
        NOT_AVAILABLE => "adr.gpu.code.notAvailable",
        _ => return crate::tr!("adr.gpu.code.other", n = c),
    };
    crate::i18n::tr(key)
}

#[cfg(test)]
mod tests {
    /// Reads (never sets) the real cards through the installed driver.
    /// `cargo test --lib adlx_reads_the_real_card -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn adlx_reads_the_real_card() {
        let adlx = super::Adlx::open().expect("ADLX");
        let gpus = adlx.read_all();
        println!("ADLX {}\n{}", adlx.version, serde_json::to_string_pretty(&gpus).unwrap());
        assert!(!gpus.is_empty());
    }
}
