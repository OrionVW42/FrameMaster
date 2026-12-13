//! NVIDIA driver settings (what the NVIDIA Control Panel's "Manage 3D settings > Global settings" changes),
//! through NVIDIA's own NVAPI in nvapi64.dll. Function numbers and the settings structure are from NVIDIA's
//! public NVAPI SDK (nvapi_interface.h / nvapi.h / NvApiDriverSettings.h).
use std::ffi::c_void;

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
    fn GetProcAddress(h: isize, name: *const u8) -> *const c_void;
}

pub const POWER_MODE: u32 = 0x1057EB71; // PREFERRED_PSTATE_ID: 1 = prefer maximum performance, 5 = optimal power (default)
pub const PRERENDER: u32 = 0x007BA09E; // PRERENDERLIMIT_ID: max pre-rendered frames, 0 = let the app decide (default)
pub const TEX_QUALITY: u32 = 0x00CE2691; // QUALITY_ENHANCEMENTS_ID: 0x14 = high performance, 0 = quality (default)
pub const SHADER_CACHE_SIZE: u32 = 0x00AC8497; // PS_SHADERDISKCACHE_MAX_SIZE_ID: 0xFFFFFFFF = unlimited, 0x4000 = 16 GB... default
pub const THREADED_OPT: u32 = 0x20C1221E; // OGL_THREAD_CONTROL_ID: 1 = on, 2 = off, 0 = auto (default)

const SETTING_SIZE: usize = 12320; // sizeof(NVDRS_SETTING_V1), #pragma pack(4)
const SETTING_VER: u32 = SETTING_SIZE as u32 | (1 << 16);
const OFF_ID: usize = 4100;
const OFF_TYPE: usize = 4104;
const OFF_LOCATION: usize = 4108;
const OFF_CURRENT: usize = 8220;

type QueryFn = unsafe extern "C" fn(u32) -> *const c_void;
type Init = unsafe extern "C" fn() -> i32;
type CreateSession = unsafe extern "C" fn(*mut isize) -> i32;
type Session = unsafe extern "C" fn(isize) -> i32;
type GetProfile = unsafe extern "C" fn(isize, *mut isize) -> i32;
type GetSetting = unsafe extern "C" fn(isize, isize, u32, *mut u8) -> i32;
type SetSetting = unsafe extern "C" fn(isize, isize, *const u8) -> i32;
type DeleteSetting = unsafe extern "C" fn(isize, isize, u32) -> i32;

pub struct Nv {
    session: isize,
    profile: isize,
    destroy: Session,
    save: Session,
    get: GetSetting,
    set: SetSetting,
    del: DeleteSetting,
}

const NVAPI_SETTING_NOT_FOUND: i32 = -160;

impl Nv {
    /// Opens the driver settings. None when there is no NVIDIA driver on this PC.
    pub fn open() -> Result<Nv, String> {
        unsafe {
            let dll = LoadLibraryW(crate::win::w("nvapi64.dll").as_ptr());
            if dll == 0 {
                return Err("no NVIDIA driver on this PC".into());
            }
            let q = GetProcAddress(dll, b"nvapi_QueryInterface\0".as_ptr());
            if q.is_null() {
                return Err("the NVIDIA driver didn't answer".into());
            }
            let q: QueryFn = std::mem::transmute(q);
            let f = |id: u32| -> Result<*const c_void, String> {
                let p = q(id);
                if p.is_null() {
                    Err("this NVIDIA driver is too old for driver settings".into())
                } else {
                    Ok(p)
                }
            };
            let init: Init = std::mem::transmute(f(0x0150E828)?);
            if init() != 0 {
                return Err("the NVIDIA driver could not start its settings service".into());
            }
            let create: CreateSession = std::mem::transmute(f(0x0694D52E)?);
            let load: Session = std::mem::transmute(f(0x375DBD6B)?);
            let global: GetProfile = std::mem::transmute(f(0x617BFF9F)?);
            let mut nv = Nv {
                session: 0,
                profile: 0,
                destroy: std::mem::transmute(f(0xDAD9CFF8)?),
                save: std::mem::transmute(f(0xFCBC7E14)?),
                get: std::mem::transmute(f(0x73BF8338)?),
                set: std::mem::transmute(f(0x577DD202)?),
                del: std::mem::transmute(f(0xE4A26362)?),
            };
            if create(&mut nv.session) != 0 {
                return Err("could not open the NVIDIA settings".into());
            }
            if load(nv.session) != 0 {
                (nv.destroy)(nv.session);
                return Err("could not read the NVIDIA settings".into());
            }
            if global(nv.session, &mut nv.profile) != 0 {
                (nv.destroy)(nv.session);
                return Err("could not find the NVIDIA global profile".into());
            }
            Ok(nv)
        }
    }

    /// (value, set_here): the current value of a global setting, and whether it was set in the global
    /// profile itself (false = inherited from the driver's defaults). None if the driver has no such setting.
    pub fn get(&self, id: u32) -> Option<(u32, bool)> {
        let mut s = vec![0u8; SETTING_SIZE];
        s[0..4].copy_from_slice(&SETTING_VER.to_le_bytes());
        let r = unsafe { (self.get)(self.session, self.profile, id, s.as_mut_ptr()) };
        if r == NVAPI_SETTING_NOT_FOUND {
            return None;
        }
        if r != 0 {
            return None;
        }
        let rd = |o: usize| u32::from_le_bytes([s[o], s[o + 1], s[o + 2], s[o + 3]]);
        Some((rd(OFF_CURRENT), rd(OFF_LOCATION) == 0))
    }

    /// Diagnostics for the self-test: the raw NVAPI answer for a setting.
    pub fn probe(&self, id: u32) -> String {
        let mut s = vec![0u8; SETTING_SIZE];
        s[0..4].copy_from_slice(&SETTING_VER.to_le_bytes());
        let r = unsafe { (self.get)(self.session, self.profile, id, s.as_mut_ptr()) };
        let rd = |o: usize| u32::from_le_bytes([s[o], s[o + 1], s[o + 2], s[o + 3]]);
        format!("{id:08x}: code {r}, value {:#x}, location {}, type {}", rd(OFF_CURRENT), rd(OFF_LOCATION), rd(OFF_TYPE))
    }

    /// Set a DWORD global setting (not saved until `save`).
    pub fn set(&self, id: u32, value: u32) -> Result<(), String> {
        let mut s = vec![0u8; SETTING_SIZE];
        s[0..4].copy_from_slice(&SETTING_VER.to_le_bytes());
        s[OFF_ID..OFF_ID + 4].copy_from_slice(&id.to_le_bytes());
        s[OFF_TYPE..OFF_TYPE + 4].copy_from_slice(&0u32.to_le_bytes()); // NVDRS_DWORD_TYPE
        s[OFF_CURRENT..OFF_CURRENT + 4].copy_from_slice(&value.to_le_bytes());
        match unsafe { (self.set)(self.session, self.profile, s.as_ptr()) } {
            0 => Ok(()),
            e => Err(format!("the NVIDIA driver refused the setting (code {e})")),
        }
    }
    /// Put a setting back to the driver's default.
    pub fn reset(&self, id: u32) -> Result<(), String> {
        match unsafe { (self.del)(self.session, self.profile, id) } {
            0 | NVAPI_SETTING_NOT_FOUND => Ok(()),
            e => Err(format!("the NVIDIA driver refused the reset (code {e})")),
        }
    }
    pub fn save(&self) -> Result<(), String> {
        match unsafe { (self.save)(self.session) } {
            0 => Ok(()),
            -137 => Err("changing NVIDIA settings needs administrator rights".into()),
            e => Err(format!("the NVIDIA driver could not save (code {e})")),
        }
    }
}
impl Drop for Nv {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.session) };
    }
}
