//! Apps that start with Windows. Switching one off works exactly like Task Manager's Startup tab:
//! the entry stays, Windows just skips it (an "approved" flag next to it), so it can be switched back on.
use crate::sys;
use crate::win;
use winreg::enums::*;
use winreg::RegKey;

#[derive(Clone)]
pub struct StartupApp {
    pub name: String,
    pub command: String,
    /// where Windows keeps the on/off flag for it
    pub hive: &'static str,
    pub approved_key: &'static str,
    pub enabled: bool,
    pub needs_admin: bool,
}

const APPROVED_RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
const APPROVED_RUN32: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run32";
const APPROVED_FOLDER: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder";

fn enabled(hive: &str, key: &str, name: &str) -> bool {
    match sys::read(hive, key, name) {
        // first byte: 02/06 = on, 03/07 = switched off
        Some((_, b)) if !b.is_empty() => b[0] & 1 == 0,
        _ => true,
    }
}

pub fn list() -> Vec<StartupApp> {
    let mut out = Vec::new();
    let sources: [(&str, &str, &'static str, &'static str, bool, u32); 3] = [
        ("HKCU", "Software\\Microsoft\\Windows\\CurrentVersion\\Run", "HKCU", APPROVED_RUN, false, 0),
        ("HKLM", "Software\\Microsoft\\Windows\\CurrentVersion\\Run", "HKLM", APPROVED_RUN, true, KEY_WOW64_64KEY),
        ("HKLM", "Software\\Microsoft\\Windows\\CurrentVersion\\Run", "HKLM", APPROVED_RUN32, true, KEY_WOW64_32KEY),
    ];
    for (h, path, ah, akey, admin, view) in sources {
        let root = RegKey::predef(if h == "HKLM" { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER });
        let Ok(k) = root.open_subkey_with_flags(path, KEY_READ | view) else { continue };
        for (name, _) in k.enum_values().flatten() {
            let command: String = k.get_value(&name).unwrap_or_default();
            if command.trim().is_empty() {
                continue;
            }
            out.push(StartupApp { enabled: enabled(ah, akey, &name), name, command, hive: ah, approved_key: akey, needs_admin: admin });
        }
    }
    // the user's Startup folder (shortcuts)
    let folder = format!("{}\\Microsoft\\Windows\\Start Menu\\Programs\\Startup", std::env::var("APPDATA").unwrap_or_default());
    let mut l = Vec::new();
    if win::list(&folder, &mut l) {
        for e in l.iter().filter(|e| !e.is_dir() && !e.name.eq_ignore_ascii_case("desktop.ini")) {
            out.push(StartupApp {
                enabled: enabled("HKCU", APPROVED_FOLDER, &e.name),
                name: e.name.clone(),
                command: win::join(&folder, &e.name),
                hive: "HKCU",
                approved_key: APPROVED_FOLDER,
                needs_admin: false,
            });
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// Entries that belong to Windows itself or a device driver (Windows Security's icon, audio services...): left alone.
pub fn is_protected(a: &StartupApp) -> bool {
    let c = a.command.to_lowercase();
    let n = a.name.to_lowercase();
    c.contains("\\windows\\system32") || c.contains("%windir%") || c.contains("\\windows\\syswow64") || c.contains("driverstore") || n == "securityhealth" || n.contains("windows defender")
}

pub fn tweak_id(a: &StartupApp) -> String {
    format!("startup:{}:{}:{}", a.hive, a.approved_key.rsplit('\\').next().unwrap_or(""), a.name)
}

/// Switch an app's start-with-Windows flag. The original flag is remembered so it can be put back.
pub fn set(j: &mut crate::journal::Journal, a: &StartupApp, on: bool) -> Result<(), String> {
    let mut b = vec![if on { 0x02 } else { 0x03 }, 0, 0, 0];
    if !on {
        // the time it was switched off (FILETIME), like Task Manager writes
        let t = win::now_ft() as u64;
        b.extend_from_slice(&t.to_le_bytes());
    } else {
        b.extend_from_slice(&[0u8; 8]);
    }
    sys::set(j, &tweak_id(a), a.hive, a.approved_key, &a.name, 3, &b)
}
