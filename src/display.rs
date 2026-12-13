//! Monitors: find the highest refresh rate each screen supports at the resolution it is set to.
//! Many gaming screens ship running at 60 Hz even though they can do 144 Hz or more.
use crate::win::w;
use std::ptr::null;

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn EnumDisplayDevicesW(device: *const u16, index: u32, dd: *mut u8, flags: u32) -> i32;
    fn EnumDisplaySettingsW(device: *const u16, mode: u32, dm: *mut u8) -> i32;
    fn ChangeDisplaySettingsExW(device: *const u16, dm: *const u8, hwnd: isize, flags: u32, param: *const u8) -> i32;
}

const DM_SIZE: usize = 220;
const DD_SIZE: usize = 840;
const ENUM_CURRENT: u32 = 0xFFFF_FFFF;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub hz: u32,
    pub bits: u32,
}
#[derive(Clone, Debug)]
pub struct Screen {
    pub device: String,
    pub name: String,
    pub current: Mode,
    /// The same resolution at the highest refresh rate the screen supports for it.
    pub best: Mode,
    /// The screen's largest resolution (for information).
    pub native: (u32, u32),
}

fn rd(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
fn wide_str(b: &[u8]) -> String {
    let v: Vec<u16> = b.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    String::from_utf16_lossy(&v)
}
fn mode_of(dm: &[u8]) -> Mode {
    Mode { bits: rd(dm, 168), width: rd(dm, 172), height: rd(dm, 176), hz: rd(dm, 184) }
}

pub fn screens() -> Vec<Screen> {
    let mut out = Vec::new();
    for i in 0..16 {
        let mut dd = vec![0u8; DD_SIZE];
        dd[0..4].copy_from_slice(&(DD_SIZE as u32).to_le_bytes());
        if unsafe { EnumDisplayDevicesW(null(), i, dd.as_mut_ptr(), 0) } == 0 {
            break;
        }
        // DISPLAY_DEVICEW: cb, DeviceName[32], DeviceString[128], StateFlags, DeviceID[128], DeviceKey[128]
        let device = wide_str(&dd[4..68]);
        let adapter = wide_str(&dd[68..324]);
        let flags = rd(&dd, 324);
        if flags & 0x1 == 0 {
            continue; // not part of the desktop
        }
        // the monitor's own name
        let mut md = vec![0u8; DD_SIZE];
        md[0..4].copy_from_slice(&(DD_SIZE as u32).to_le_bytes());
        let monitor = if unsafe { EnumDisplayDevicesW(w(&device).as_ptr(), 0, md.as_mut_ptr(), 0) } != 0 { wide_str(&md[68..324]) } else { String::new() };
        let dw = w(&device);
        let mut dm = vec![0u8; DM_SIZE];
        dm[68..70].copy_from_slice(&(DM_SIZE as u16).to_le_bytes());
        if unsafe { EnumDisplaySettingsW(dw.as_ptr(), ENUM_CURRENT, dm.as_mut_ptr()) } == 0 {
            continue;
        }
        let current = mode_of(&dm);
        let mut best = current;
        let mut modes = Vec::new();
        for k in 0..4096 {
            let mut m = vec![0u8; DM_SIZE];
            m[68..70].copy_from_slice(&(DM_SIZE as u16).to_le_bytes());
            if unsafe { EnumDisplaySettingsW(dw.as_ptr(), k, m.as_mut_ptr()) } == 0 {
                break;
            }
            let md = mode_of(&m);
            if md.bits >= 24 && md.hz >= 24 {
                modes.push(md);
            }
        }
        // keep the resolution the user chose (some play at a lower one on purpose); find the fastest refresh for it
        if let Some(hz) = modes.iter().filter(|m| m.width == current.width && m.height == current.height).map(|m| m.hz).max() {
            best = Mode { width: current.width, height: current.height, hz: hz.max(current.hz), bits: current.bits.max(24) };
        }
        let native = modes.iter().max_by_key(|m| (m.width as u64 * m.height as u64, m.hz)).map(|m| (m.width, m.height)).unwrap_or((current.width, current.height));
        let name = if monitor.is_empty() || monitor.contains("Generic") { format!("Screen on {adapter}") } else { monitor };
        out.push(Screen { device, name, current, best, native });
    }
    out
}

/// Switch one screen to a mode. Tests it with Windows first, then saves it so it sticks after a restart.
pub fn set_mode(device: &str, m: Mode) -> Result<(), String> {
    let dw = w(device);
    let mut dm = vec![0u8; DM_SIZE];
    dm[68..70].copy_from_slice(&(DM_SIZE as u16).to_le_bytes());
    unsafe { EnumDisplaySettingsW(dw.as_ptr(), ENUM_CURRENT, dm.as_mut_ptr()) };
    dm[168..172].copy_from_slice(&m.bits.max(24).to_le_bytes());
    dm[172..176].copy_from_slice(&m.width.to_le_bytes());
    dm[176..180].copy_from_slice(&m.height.to_le_bytes());
    dm[184..188].copy_from_slice(&m.hz.to_le_bytes());
    let fields: u32 = 0x40000 | 0x80000 | 0x100000 | 0x400000;
    dm[72..76].copy_from_slice(&fields.to_le_bytes());
    let test = unsafe { ChangeDisplaySettingsExW(dw.as_ptr(), dm.as_ptr(), 0, 0x2, null()) };
    if test != 0 {
        return Err(format!("this screen doesn't accept {}x{} at {} Hz (code {test})", m.width, m.height, m.hz));
    }
    match unsafe { ChangeDisplaySettingsExW(dw.as_ptr(), dm.as_ptr(), 0, 0x1, null()) } {
        0 => Ok(()),
        1 => Err("Windows needs a restart to switch this screen".into()),
        e => Err(format!("Windows refused the screen mode (code {e})")),
    }
}
