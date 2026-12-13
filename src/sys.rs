//! Windows access used by the changes: registry, power plans, services, mouse/keyboard settings,
//! PC information and restore points. Every function that changes something has a matching way back.
#![allow(dead_code)]
use crate::journal::{Journal, Orig};
use crate::win::w;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use winreg::enums::*;
use winreg::{RegKey, RegValue};

// ---------- registry ----------
pub fn hive(h: &str) -> RegKey {
    RegKey::predef(match h {
        "HKLM" => HKEY_LOCAL_MACHINE,
        "HKU" => HKEY_USERS,
        _ => HKEY_CURRENT_USER,
    })
}
fn flags(h: &str) -> u32 {
    if h == "HKLM" {
        KEY_WOW64_64KEY
    } else {
        0
    }
}
fn reg_type(t: u32) -> RegType {
    match t {
        1 => REG_SZ,
        2 => REG_EXPAND_SZ,
        3 => REG_BINARY,
        4 => REG_DWORD,
        7 => REG_MULTI_SZ,
        11 => REG_QWORD,
        _ => REG_BINARY,
    }
}
pub fn read(h: &str, path: &str, name: &str) -> Option<(u32, Vec<u8>)> {
    let k = hive(h).open_subkey_with_flags(path, KEY_READ | flags(h)).ok()?;
    let v = k.get_raw_value(name).ok()?;
    Some((v.vtype as u32, v.bytes))
}
/// False when Windows won't even let this account read the key (some settings are admin-only to read).
pub fn can_read(h: &str, path: &str) -> bool {
    match hive(h).open_subkey_with_flags(path, KEY_READ | flags(h)) {
        Ok(_) => true,
        Err(e) => e.raw_os_error() != Some(5),
    }
}
pub fn dword(h: &str, path: &str, name: &str) -> Option<u32> {
    let (t, b) = read(h, path, name)?;
    if t == 4 && b.len() >= 4 {
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    } else {
        None
    }
}
pub fn string(h: &str, path: &str, name: &str) -> Option<String> {
    let k = hive(h).open_subkey_with_flags(path, KEY_READ | flags(h)).ok()?;
    k.get_value::<String, _>(name).ok()
}
fn write_raw(h: &str, path: &str, name: &str, t: u32, bytes: &[u8]) -> Result<(), String> {
    let (k, _) = hive(h).create_subkey_with_flags(path, KEY_ALL_ACCESS | flags(h)).map_err(|e| err(e, h))?;
    k.set_raw_value(name, &RegValue { bytes: bytes.to_vec(), vtype: reg_type(t) }).map_err(|e| err(e, h))
}
fn delete(h: &str, path: &str, name: &str) -> Result<(), String> {
    match hive(h).open_subkey_with_flags(path, KEY_ALL_ACCESS | flags(h)) {
        Ok(k) => match k.delete_value(name) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(err(e, h)),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(err(e, h)),
    }
}
fn err(e: std::io::Error, h: &str) -> String {
    if e.raw_os_error() == Some(5) {
        if h == "HKCU" {
            "Windows refused the change".into()
        } else {
            "needs administrator rights".into()
        }
    } else {
        e.to_string()
    }
}
fn sz_bytes(s: &str) -> Vec<u8> {
    s.encode_utf16().chain(Some(0)).flat_map(|c| c.to_le_bytes()).collect()
}
/// Change a registry value, remembering the original in the journal first.
pub fn set(j: &mut Journal, tweak: &str, h: &str, path: &str, name: &str, t: u32, bytes: &[u8]) -> Result<(), String> {
    j.remember(tweak, Orig::Reg { hive: h.into(), path: path.into(), name: name.into(), value: read(h, path, name) })?;
    write_raw(h, path, name, t, bytes)
}
/// Remove a registry value (undo of something that didn't exist before).
pub fn remove_value(h: &str, path: &str, name: &str) -> Result<(), String> {
    delete(h, path, name)
}
/// Write a text value without journaling (used when the journal holds a finer-grained record).
pub fn put_string(h: &str, path: &str, name: &str, v: &str) -> Result<(), String> {
    write_raw(h, path, name, 1, &sz_bytes(v))
}
pub fn set_dword(j: &mut Journal, tweak: &str, h: &str, path: &str, name: &str, v: u32) -> Result<(), String> {
    set(j, tweak, h, path, name, 4, &v.to_le_bytes())
}
pub fn set_string(j: &mut Journal, tweak: &str, h: &str, path: &str, name: &str, v: &str) -> Result<(), String> {
    set(j, tweak, h, path, name, 1, &sz_bytes(v))
}
pub fn restore_reg(hive_: &str, path: &str, name: &str, value: &Option<(u32, Vec<u8>)>) -> Result<(), String> {
    match value {
        Some((t, b)) => write_raw(hive_, path, name, *t, b),
        None => delete(hive_, path, name),
    }
}

// ---------- admin / reboot ----------
pub fn is_admin() -> bool {
    crate::win::is_admin()
}

// ---------- power ----------
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);
impl Guid {
    pub fn parse(s: &str) -> Option<Guid> {
        let h: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        if h.len() != 32 {
            return None;
        }
        let b = |i: usize, n: usize| u64::from_str_radix(&h[i..i + n], 16).ok();
        let mut tail = [0u8; 8];
        for (k, t) in tail.iter_mut().enumerate() {
            *t = b(16 + k * 2, 2)? as u8;
        }
        Some(Guid(b(0, 8)? as u32, b(8, 4)? as u16, b(12, 4)? as u16, tail))
    }
    pub fn text(&self) -> String {
        format!(
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            self.0, self.1, self.2, self.3[0], self.3[1], self.3[2], self.3[3], self.3[4], self.3[5], self.3[6], self.3[7]
        )
    }
}
pub const PLAN_BALANCED: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
pub const PLAN_HIGH: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
pub const PLAN_ULTIMATE: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";
pub const MODE_BEST_PERFORMANCE: &str = "ded574b5-45a0-4f42-8737-46345c09c238";
pub const MODE_BALANCED: &str = "00000000-0000-0000-0000-000000000000";

#[link(name = "powrprof", kind = "raw-dylib")]
extern "system" {
    fn PowerGetActiveScheme(root: isize, guid: *mut *mut Guid) -> u32;
    fn PowerSetActiveScheme(root: isize, guid: *const Guid) -> u32;
    fn PowerDuplicateScheme(root: isize, src: *const Guid, dest: *mut *mut Guid) -> u32;
    fn PowerReadFriendlyName(root: isize, scheme: *const Guid, sub: *const Guid, setting: *const Guid, buf: *mut u8, size: *mut u32) -> u32;
    fn PowerEnumerate(root: isize, scheme: *const Guid, sub: *const Guid, level: u32, index: u32, buf: *mut u8, size: *mut u32) -> u32;
    fn PowerGetEffectiveOverlayScheme(guid: *mut Guid) -> u32;
    fn PowerReadACValueIndex(root: isize, scheme: *const Guid, sub: *const Guid, setting: *const Guid, value: *mut u32) -> u32;
    fn PowerWriteACValueIndex(root: isize, scheme: *const Guid, sub: *const Guid, setting: *const Guid, value: u32) -> u32;
    fn PowerSetActiveOverlayScheme(guid: Guid) -> u32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn LocalFree(p: *mut c_void) -> *mut c_void;
    fn GlobalMemoryStatusEx(m: *mut [u64; 8]) -> i32;
    fn GetSystemPowerStatus(s: *mut [u8; 12]) -> i32;
}

pub fn active_plan() -> Option<Guid> {
    unsafe {
        let mut p: *mut Guid = null_mut();
        if PowerGetActiveScheme(0, &mut p) != 0 || p.is_null() {
            return None;
        }
        let g = *p;
        LocalFree(p as *mut c_void);
        Some(g)
    }
}
pub fn plan_name(g: &Guid) -> String {
    unsafe {
        let mut size = 0u32;
        PowerReadFriendlyName(0, g, null(), null(), null_mut(), &mut size);
        if size == 0 {
            return g.text();
        }
        let mut buf = vec![0u8; size as usize];
        if PowerReadFriendlyName(0, g, null(), null(), buf.as_mut_ptr(), &mut size) != 0 {
            return g.text();
        }
        let wide: Vec<u16> = buf.chunks(2).map(|c| u16::from_le_bytes([c[0], c.get(1).copied().unwrap_or(0)])).take_while(|&c| c != 0).collect();
        String::from_utf16_lossy(&wide)
    }
}
/// Every power plan on this PC.
pub fn plans() -> Vec<Guid> {
    let mut v = Vec::new();
    unsafe {
        for i in 0..64 {
            let mut g = Guid::default();
            let mut size = std::mem::size_of::<Guid>() as u32;
            if PowerEnumerate(0, null(), null(), 16, i, &mut g as *mut Guid as *mut u8, &mut size) != 0 {
                break;
            }
            v.push(g);
        }
    }
    v
}
pub fn set_plan(g: &Guid) -> Result<(), String> {
    match unsafe { PowerSetActiveScheme(0, g) } {
        0 => Ok(()),
        5 => Err("needs administrator rights".into()),
        e => Err(format!("Windows refused the power plan (code {e})")),
    }
}
/// Makes a copy of the built-in Ultimate Performance plan (hidden on most PCs) and returns it.
pub fn add_ultimate_plan() -> Result<Guid, String> {
    // reuse an existing High/Ultimate performance plan if there is one
    for g in plans() {
        let n = plan_name(&g).to_lowercase();
        if n.contains("ultimate performance") || n.contains("high performance") || g.text() == PLAN_HIGH {
            return Ok(g);
        }
    }
    let src = Guid::parse(PLAN_ULTIMATE).ok_or("bad guid")?;
    unsafe {
        let mut p: *mut Guid = null_mut();
        let r = PowerDuplicateScheme(0, &src, &mut p);
        if r != 0 || p.is_null() {
            let src = Guid::parse(PLAN_HIGH).ok_or("bad guid")?;
            let r2 = PowerDuplicateScheme(0, &src, &mut p);
            if r2 != 0 || p.is_null() {
                return Err(format!("Windows could not add a performance plan (code {r})"));
            }
        }
        let g = *p;
        LocalFree(p as *mut c_void);
        Ok(g)
    }
}
pub const SUB_USB: &str = "2a737441-1930-4402-8d77-b2bebba308a3";
pub const SET_USB_SUSPEND: &str = "48e6b7a6-50f5-4782-a5d4-53bb8f07e226";
pub const SUB_PCIE: &str = "501a4d13-42af-4429-9fd1-a8218c268e20";
pub const SET_PCIE_ASPM: &str = "ee12f906-d277-404b-b6da-e5fa1a576df5";
pub const SUB_WIFI: &str = "19cbb8fa-5279-450e-9fac-8a3d5fedd0c1";
pub const SET_WIFI_POWER: &str = "12bbebe6-58d6-4636-95bb-3217ef867c1a";

/// The plugged-in value of one setting in the active power plan. None if this PC doesn't have that setting.
pub fn power_value(sub: &str, setting: &str) -> Option<u32> {
    let scheme = active_plan()?;
    power_value_in(&scheme, sub, setting)
}
pub fn power_value_in(scheme: &Guid, sub: &str, setting: &str) -> Option<u32> {
    let (s, t) = (Guid::parse(sub)?, Guid::parse(setting)?);
    let mut v = 0u32;
    if unsafe { PowerReadACValueIndex(0, scheme, &s, &t, &mut v) } == 0 {
        Some(v)
    } else {
        None
    }
}
/// Write a plugged-in power setting and re-apply the plan so it takes effect now.
pub fn write_power_value(scheme: &Guid, sub: &str, setting: &str, value: u32) -> Result<(), String> {
    let (s, t) = (Guid::parse(sub).ok_or("bad guid")?, Guid::parse(setting).ok_or("bad guid")?);
    match unsafe { PowerWriteACValueIndex(0, scheme, &s, &t, value) } {
        0 => {}
        5 => return Err("needs administrator rights".into()),
        e => return Err(format!("Windows refused the power setting (code {e})")),
    }
    if active_plan().as_ref() == Some(scheme) {
        set_plan(scheme)?;
    }
    Ok(())
}
/// Change a plugged-in power setting in the active plan, remembering the original.
pub fn set_power_value(j: &mut Journal, tweak: &str, sub: &str, setting: &str, value: u32) -> Result<(), String> {
    let scheme = active_plan().ok_or("could not read the power plan")?;
    let cur = power_value_in(&scheme, sub, setting).ok_or("this PC doesn't have this power setting")?;
    j.remember(tweak, Orig::PowerValue { scheme: scheme.text(), sub: sub.into(), setting: setting.into(), value: cur })?;
    write_power_value(&scheme, sub, setting, value)
}

pub fn power_mode() -> Option<Guid> {
    let mut g = Guid::default();
    if unsafe { PowerGetEffectiveOverlayScheme(&mut g) } == 0 {
        Some(g)
    } else {
        None
    }
}
pub fn set_power_mode(g: &Guid) -> Result<(), String> {
    match unsafe { PowerSetActiveOverlayScheme(*g) } {
        0 => Ok(()),
        e => Err(format!("Windows refused the power mode (code {e})")),
    }
}

// ---------- services ----------
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn OpenSCManagerW(machine: *const u16, db: *const u16, access: u32) -> isize;
    fn OpenServiceW(scm: isize, name: *const u16, access: u32) -> isize;
    fn QueryServiceConfigW(h: isize, cfg: *mut u8, size: u32, needed: *mut u32) -> i32;
    fn QueryServiceConfig2W(h: isize, level: u32, buf: *mut u8, size: u32, needed: *mut u32) -> i32;
    fn ChangeServiceConfigW(h: isize, ty: u32, start: u32, err: u32, bin: *const u16, group: *const u16, tag: *mut u32, deps: *const u16, user: *const u16, pass: *const u16, display: *const u16) -> i32;
    fn ChangeServiceConfig2W(h: isize, level: u32, info: *const c_void) -> i32;
    fn ControlService(h: isize, ctl: u32, st: *mut [u32; 7]) -> i32;
    fn StartServiceW(h: isize, n: u32, args: *const *const u16) -> i32;
    fn QueryServiceStatus(h: isize, st: *mut [u32; 7]) -> i32;
    fn CloseServiceHandle(h: isize) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetLastError() -> u32;
}
pub struct SvcInfo {
    pub start: u32,
    pub delayed: bool,
    pub running: bool,
}
/// Start type (2 automatic, 3 manual, 4 disabled), delayed flag, running now. None if the service isn't on this PC.
pub fn service(name: &str) -> Option<SvcInfo> {
    unsafe {
        let scm = OpenSCManagerW(null(), null(), 1);
        if scm == 0 {
            return None;
        }
        let h = OpenServiceW(scm, w(name).as_ptr(), 0x1 | 0x4);
        if h == 0 {
            CloseServiceHandle(scm);
            return None;
        }
        let mut buf = vec![0u8; 8192];
        let mut need = 0u32;
        let ok = QueryServiceConfigW(h, buf.as_mut_ptr(), buf.len() as u32, &mut need) != 0;
        let start = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
        let mut d = [0u8; 8];
        let delayed = QueryServiceConfig2W(h, 3, d.as_mut_ptr(), 8, &mut need) != 0 && d[0] != 0;
        let mut st = [0u32; 7];
        let running = QueryServiceStatus(h, &mut st) != 0 && st[1] == 4;
        CloseServiceHandle(h);
        CloseServiceHandle(scm);
        if ok {
            Some(SvcInfo { start, delayed, running })
        } else {
            None
        }
    }
}
/// Set a service's start type (and stop it now when disabling). Remembers the original.
pub fn set_service(j: &mut Journal, tweak: &str, name: &str, start: u32) -> Result<(), String> {
    let cur = service(name).ok_or("this service isn't on this PC")?;
    j.remember(tweak, Orig::Service { name: name.into(), start: cur.start, delayed: cur.delayed })?;
    change_service(name, start, None, start == 4)
}
pub fn change_service(name: &str, start: u32, delayed: Option<bool>, stop_now: bool) -> Result<(), String> {
    unsafe {
        let scm = OpenSCManagerW(null(), null(), 1);
        if scm == 0 {
            return Err("needs administrator rights".into());
        }
        let h = OpenServiceW(scm, w(name).as_ptr(), 0x2 | 0x4 | 0x10 | 0x20);
        if h == 0 {
            let e = GetLastError();
            CloseServiceHandle(scm);
            return Err(if e == 5 { "needs administrator rights".into() } else { format!("could not open the service (code {e})") });
        }
        let ok = ChangeServiceConfigW(h, 0xFFFF_FFFF, start, 0xFFFF_FFFF, null(), null(), null_mut(), null(), null(), null(), null()) != 0;
        let e = GetLastError();
        if ok {
            if let Some(dl) = delayed {
                let v: i32 = dl as i32;
                ChangeServiceConfig2W(h, 3, &v as *const i32 as *const c_void);
            }
            let mut st = [0u32; 7];
            if stop_now {
                ControlService(h, 1, &mut st);
            } else if start == 2 {
                StartServiceW(h, 0, null());
            }
        }
        CloseServiceHandle(h);
        CloseServiceHandle(scm);
        if ok {
            Ok(())
        } else if e == 5 {
            Err("needs administrator rights".into())
        } else {
            Err(format!("Windows refused (code {e})"))
        }
    }
}

// ---------- mouse / keyboard (SystemParametersInfo) ----------
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn SystemParametersInfoW(action: u32, param: u32, pv: *mut c_void, ini: u32) -> i32;
}
const SPIF_SAVE: u32 = 0x1 | 0x2;
/// Mouse: [threshold1, threshold2, acceleration]. acceleration 0 = "Enhance pointer precision" off.
pub fn mouse() -> [i32; 3] {
    let mut m = [0i32; 3];
    unsafe { SystemParametersInfoW(0x0003, 0, m.as_mut_ptr() as *mut c_void, 0) };
    m
}
pub fn set_mouse(m: [i32; 3]) -> Result<(), String> {
    let mut m = m;
    if unsafe { SystemParametersInfoW(0x0004, 0, m.as_mut_ptr() as *mut c_void, SPIF_SAVE) } != 0 {
        Ok(())
    } else {
        Err("Windows refused the mouse setting".into())
    }
}
/// Minimize / maximize window animations (ANIMATIONINFO.iMinAnimate): 1 on, 0 off.
pub fn animations() -> Option<u32> {
    let mut a = [8u32, 0];
    if unsafe { SystemParametersInfoW(0x0048, 8, a.as_mut_ptr() as *mut c_void, 0) } != 0 {
        Some(a[1])
    } else {
        None
    }
}
pub fn set_animations(on: u32) -> Result<(), String> {
    let mut a = [8u32, on];
    if unsafe { SystemParametersInfoW(0x0049, 8, a.as_mut_ptr() as *mut c_void, SPIF_SAVE) } != 0 {
        Ok(())
    } else {
        Err("Windows refused the animation setting".into())
    }
}
/// Sticky / Filter / Toggle keys flags (the shortcut pop-ups that interrupt games).
/// which: 0x3A sticky, 0x32 filter, 0x34 toggle (the GET codes; SET = GET+1).
pub fn access_flags(get: u32) -> Option<u32> {
    unsafe {
        if get == 0x32 {
            // FILTERKEYS: cbSize, dwFlags, iWaitMSec, iDelayMSec, iRepeatMSec, iBounceMSec
            let mut s = [24u32, 0, 0, 0, 0, 0];
            if SystemParametersInfoW(get, 24, s.as_mut_ptr() as *mut c_void, 0) != 0 {
                return Some(s[1]);
            }
        } else {
            let mut s = [8u32, 0];
            if SystemParametersInfoW(get, 8, s.as_mut_ptr() as *mut c_void, 0) != 0 {
                return Some(s[1]);
            }
        }
        None
    }
}
pub fn set_access_flags(get: u32, flags: u32) -> Result<(), String> {
    unsafe {
        let ok = if get == 0x32 {
            let mut s = [24u32, 0, 0, 0, 0, 0];
            SystemParametersInfoW(get, 24, s.as_mut_ptr() as *mut c_void, 0);
            s[1] = flags;
            SystemParametersInfoW(get + 1, 24, s.as_mut_ptr() as *mut c_void, SPIF_SAVE)
        } else {
            let mut s = [8u32, flags];
            SystemParametersInfoW(get + 1, 8, s.as_mut_ptr() as *mut c_void, SPIF_SAVE)
        };
        if ok != 0 {
            Ok(())
        } else {
            Err("Windows refused the keyboard setting".into())
        }
    }
}

// ---------- PC information ----------
pub struct Gpu {
    pub name: String,
    pub vendor: &'static str,
}
pub struct PcInfo {
    pub cpu: String,
    pub ram_gb: f64,
    pub gpus: Vec<Gpu>,
    pub laptop: bool,
    pub windows: String,
}
pub fn pc_info() -> PcInfo {
    let cpu = string("HKLM", "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", "ProcessorNameString").unwrap_or_default().trim().to_string();
    let ram_gb = unsafe {
        let mut buf = [0u64; 8];
        buf[0] = 64;
        if GlobalMemoryStatusEx(&mut buf) != 0 {
            buf[1] as f64 / 1024f64.powi(3)
        } else {
            0.0
        }
    };
    let mut gpus = Vec::new();
    let class = "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}";
    if let Ok(k) = hive("HKLM").open_subkey_with_flags(class, KEY_READ | KEY_WOW64_64KEY) {
        for sub in k.enum_keys().flatten().filter(|s| s.len() == 4 && s.chars().all(|c| c.is_ascii_digit())) {
            let Ok(s) = k.open_subkey(&sub) else { continue };
            let name: String = s.get_value("DriverDesc").unwrap_or_default();
            let dev: String = s.get_value("MatchingDeviceId").unwrap_or_default();
            let low = dev.to_lowercase();
            if name.is_empty() || low.contains("ven_1414") || name.to_lowercase().contains("basic display") || name.to_lowercase().contains("remote") {
                continue;
            }
            let vendor = if low.contains("ven_10de") {
                "NVIDIA"
            } else if low.contains("ven_1002") {
                "AMD"
            } else if low.contains("ven_8086") {
                "Intel"
            } else {
                "Other"
            };
            if !gpus.iter().any(|g: &Gpu| g.name == name) {
                gpus.push(Gpu { name, vendor });
            }
        }
    }
    let mut ps = [0u8; 12];
    let laptop = unsafe { GetSystemPowerStatus(&mut ps) } != 0 && ps[1] != 128 && ps[1] != 255;
    let nt = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
    let build: String = string("HKLM", nt, "CurrentBuild").unwrap_or_default();
    let disp: String = string("HKLM", nt, "DisplayVersion").unwrap_or_default();
    let b: u32 = build.parse().unwrap_or(0);
    let windows = format!("Windows {} {} (build {})", if b >= 22000 { "11" } else { "10" }, disp, build);
    PcInfo { cpu, ram_gb, gpus, laptop, windows }
}

// ---------- restore point ----------
#[link(name = "srclient", kind = "raw-dylib")]
extern "system" {
    fn SRSetRestorePointW(info: *const u8, status: *mut u8) -> i32;
}
/// Asks Windows to make a restore point (needs administrator and System Protection switched on).
pub fn restore_point(description: &str) -> Result<(), String> {
    let mut info = vec![0u8; 528];
    info[0..4].copy_from_slice(&100u32.to_le_bytes()); // BEGIN_SYSTEM_CHANGE
    info[4..8].copy_from_slice(&12u32.to_le_bytes()); // MODIFY_SETTINGS
    for (k, c) in description.encode_utf16().take(255).enumerate() {
        info[16 + k * 2..18 + k * 2].copy_from_slice(&c.to_le_bytes());
    }
    let mut status = vec![0u8; 16];
    let ok = unsafe { SRSetRestorePointW(info.as_ptr(), status.as_mut_ptr()) } != 0;
    let code = u32::from_le_bytes([status[0], status[1], status[2], status[3]]);
    if !ok {
        return Err(match code {
            1058 => "System Protection is switched off on this PC, so no restore point was made".into(),
            5 => "needs administrator rights".into(),
            c => format!("Windows did not make a restore point (code {c})"),
        });
    }
    // close the change so the point is kept (STATEMGRSTATUS is byte-packed: the sequence number sits at offset 4)
    let seq = &status[4..12];
    info[0..4].copy_from_slice(&101u32.to_le_bytes()); // END_SYSTEM_CHANGE
    info[8..16].copy_from_slice(seq);
    unsafe { SRSetRestorePointW(info.as_ptr(), status.as_mut_ptr()) };
    Ok(())
}
