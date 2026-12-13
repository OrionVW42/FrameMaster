//! Every change FrameMaster can make. Each one can tell whether it is already in place, apply itself
//! (writing the original to the undo journal first) and be undone from the journal.
//! Left out on purpose: switching off Defender, Windows Update or the firewall, removing system apps,
//! boot-configuration hacks, and old network "tweaks" that measurably do nothing or make things worse.
use crate::display::{self, Screen};
use crate::games::Game;
use crate::journal::{Journal, Orig};
use crate::nvidia::{self, Nv};
use crate::sys::{self, Guid, PcInfo};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Cat {
    Windows,
    Power,
    Graphics,
    Background,
    /// Health checks: settings that hurt games, often left behind by other "tweak" tools.
    Repair,
    Advanced,
}
pub const CATS: [Cat; 6] = [Cat::Windows, Cat::Power, Cat::Graphics, Cat::Background, Cat::Repair, Cat::Advanced];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Level {
    /// Clear win, no real downside: part of "Apply all recommended".
    Recommended,
    /// Helps some PCs or some people; has a small cost explained next to it.
    Optional,
    /// Real trade-off (for example lower security). Never applied unless picked by hand.
    Advanced,
}

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    On,
    Off,
    /// Some parts are in place (text says which).
    Partial(String),
    /// Doesn't apply to this PC (text says why).
    NotHere(String),
    /// Can't be checked from this account (Windows only lets administrators read it).
    Unknown(String),
}

/// What the changes need to know about this PC.
pub struct Ctx {
    pub pc: PcInfo,
    pub screens: Vec<Screen>,
    pub games: Vec<Game>,
    pub nvidia: bool,
    /// Two graphics chips (a laptop or PC with a built-in and a separate GPU).
    pub hybrid: bool,
    pub admin: bool,
}
impl Ctx {
    pub fn gather() -> Ctx {
        let pc = sys::pc_info();
        let nvidia = pc.gpus.iter().any(|g| g.vendor == "NVIDIA");
        let hybrid = pc.gpus.len() >= 2;
        Ctx { screens: display::screens(), games: crate::games::find(), nvidia, hybrid, admin: sys::is_admin(), pc }
    }
}

pub struct Tweak {
    pub id: &'static str,
    pub cat: Cat,
    pub title: &'static str,
    /// What it does, in plain words.
    pub what: &'static str,
    /// What you get.
    pub gain: &'static str,
    /// The catch, if any.
    pub cost: &'static str,
    pub level: Level,
    pub admin: bool,
    pub restart: bool,
    pub detect: fn(&Ctx) -> State,
    pub apply: fn(&Ctx, &mut Journal) -> Result<String, String>,
}

// ---------- small helpers ----------
const GAMEBAR: &str = "Software\\Microsoft\\GameBar";
const GAMECFG: &str = "System\\GameConfigStore";
const GAMEDVR: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\GameDVR";
const GFXDRV: &str = "SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers";
const DXPREF: &str = "Software\\Microsoft\\DirectX\\UserGpuPreferences";
const DXGLOBAL: &str = "DirectXUserGlobalSettings";
const PERSONALIZE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
const THROTTLE: &str = "SYSTEM\\CurrentControlSet\\Control\\Power\\PowerThrottling";
const DO_SETTINGS: &str = "S-1-5-20\\Software\\Microsoft\\Windows\\CurrentVersion\\DeliveryOptimization\\Settings";
const MMPROFILE: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile";
const HVCI: &str = "SYSTEM\\CurrentControlSet\\Control\\DeviceGuard\\Scenarios\\HypervisorEnforcedCodeIntegrity";
const BGAPPS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\BackgroundAccessApplications";
const SEARCH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Search";
const EDGE_POLICY: &str = "SOFTWARE\\Policies\\Microsoft\\Edge";
const MEMMGMT: &str = "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Memory Management";
const FILESYS: &str = "SYSTEM\\CurrentControlSet\\Control\\FileSystem";

fn pv_detect(sub: &str, setting: &str, want: u32) -> State {
    match sys::power_value(sub, setting) {
        None => State::NotHere("this PC doesn't have this power setting".into()),
        Some(v) => yes(v == want),
    }
}
fn edge_installed() -> bool {
    let pf86 = std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| "C:\\Program Files (x86)".into());
    let pf = std::env::var("ProgramW6432").unwrap_or_else(|_| "C:\\Program Files".into());
    [pf86, pf].iter().any(|b| crate::win::file_exists(&format!("{b}\\Microsoft\\Edge\\Application\\msedge.exe")))
}
/// The page file list (REG_MULTI_SZ): empty means the page file was switched off.
fn paging_files() -> Option<Vec<String>> {
    let (t, b) = sys::read("HKLM", MEMMGMT, "PagingFiles")?;
    if t != 7 {
        return None;
    }
    let w: Vec<u16> = b.chunks(2).map(|c| u16::from_le_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect();
    Some(String::from_utf16_lossy(&w).split('\0').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
}

fn yes(b: bool) -> State {
    if b {
        State::On
    } else {
        State::Off
    }
}
/// "SwapEffectUpgradeEnable=1;VRROptimizeEnable=0;" -> value of one key
fn dx_global(key: &str) -> Option<String> {
    let s = sys::string("HKCU", DXPREF, DXGLOBAL)?;
    s.split(';').filter_map(|kv| kv.split_once('=')).find(|(k, _)| k.trim().eq_ignore_ascii_case(key)).map(|(_, v)| v.trim().to_string())
}
/// "A=1;B=2;" with one key set, every other key kept as it was.
pub fn merge_kv(cur: &str, key: &str, value: &str) -> String {
    let mut parts: Vec<(String, String)> =
        cur.split(';').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).filter(|(k, _)| !k.is_empty()).collect();
    match parts.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
        Some(p) => p.1 = value.to_string(),
        None => parts.push((key.to_string(), value.to_string())),
    }
    parts.iter().map(|(k, v)| format!("{k}={v};")).collect()
}
/// The same text with one key taken out.
pub fn remove_kv(cur: &str, key: &str) -> String {
    cur.split(';').filter_map(|kv| kv.split_once('=')).filter(|(k, _)| !k.trim().eq_ignore_ascii_case(key) && !k.trim().is_empty()).map(|(k, v)| format!("{}={};", k.trim(), v.trim())).collect()
}
/// Set one "key=value;" part of a registry text, remembering only that part (other parts are left alone).
fn set_kv(j: &mut Journal, tweak: &str, h: &str, path: &str, name: &str, key: &str, value: &str) -> Result<(), String> {
    let cur = sys::string(h, path, name);
    let existed = cur.is_some();
    let cur = cur.unwrap_or_default();
    let old = cur.split(';').filter_map(|kv| kv.split_once('=')).find(|(k, _)| k.trim().eq_ignore_ascii_case(key)).map(|(_, v)| v.trim().to_string());
    j.remember(tweak, Orig::Kv { hive: h.into(), path: path.into(), name: name.into(), key: key.into(), value: old, existed })?;
    sys::put_string(h, path, name, &merge_kv(&cur, key, value))
}
fn set_dx_global(j: &mut Journal, tweak: &str, key: &str, value: &str) -> Result<(), String> {
    set_kv(j, tweak, "HKCU", DXPREF, DXGLOBAL, key, value)
}
fn nv_get(id: u32) -> Option<u32> {
    Nv::open().ok()?.get(id).map(|(v, _)| v)
}
fn nv_detect(ctx: &Ctx, id: u32, want: u32) -> State {
    if !ctx.nvidia {
        return State::NotHere("no NVIDIA graphics on this PC".into());
    }
    match Nv::open() {
        Err(e) => State::NotHere(e),
        Ok(nv) => match nv.get(id) {
            Some((v, _)) => yes(v == want),
            None => State::Off,
        },
    }
}
fn nv_apply(tweak: &str, j: &mut Journal, id: u32, value: u32) -> Result<(), String> {
    let nv = Nv::open()?;
    let orig = nv.get(id).and_then(|(v, here)| if here { Some(v) } else { None });
    j.remember(tweak, Orig::Nvidia { id, value: orig })?;
    nv.set(id, value)?;
    nv.save()
}
fn svc_detect(name: &str, want_disabled: bool) -> State {
    match sys::service(name) {
        None => State::NotHere("this service isn't on this PC".into()),
        Some(s) => yes((s.start == 4) == want_disabled),
    }
}

// ---------- the list ----------
pub fn all() -> Vec<Tweak> {
    vec![
        // ----- Windows -----
        Tweak {
            id: "game_mode",
            cat: Cat::Windows,
            title: "Game Mode on",
            what: "Windows' own Game Mode: while a game runs, Windows holds back updates, driver installs and other background work and gives the game priority.",
            gain: "Steadier frame rates, fewer surprise hitches from background work.",
            cost: "None. It is Microsoft's recommended setting for gaming.",
            level: Level::Recommended,
            admin: false,
            restart: false,
            detect: |_| yes(sys::dword("HKCU", GAMEBAR, "AutoGameModeEnabled").unwrap_or(1) == 1),
            apply: |_, j| {
                sys::set_dword(j, "game_mode", "HKCU", GAMEBAR, "AutoGameModeEnabled", 1)?;
                sys::set_dword(j, "game_mode", "HKCU", GAMEBAR, "AllowAutoGameMode", 1)?;
                Ok("Game Mode is on".into())
            },
        },
        Tweak {
            id: "game_dvr_off",
            cat: Cat::Windows,
            title: "Game Bar background recording off",
            what: "Stops Xbox Game Bar from constantly recording your games in the background (for \"record what happened\").",
            gain: "Frees up GPU and disk work that otherwise runs the whole time you play.",
            cost: "Game Bar can't save the last few minutes after the fact. Recording by hand (Win+Alt+R) and the Game Bar overlay still work.",
            level: Level::Recommended,
            admin: false,
            restart: false,
            detect: |_| yes(sys::dword("HKCU", GAMECFG, "GameDVR_Enabled") == Some(0)),
            apply: |_, j| {
                sys::set_dword(j, "game_dvr_off", "HKCU", GAMECFG, "GameDVR_Enabled", 0)?;
                sys::set_dword(j, "game_dvr_off", "HKCU", GAMEDVR, "AppCaptureEnabled", 0)?;
                Ok("background recording is off".into())
            },
        },
        Tweak {
            id: "hags",
            cat: Cat::Windows,
            title: "Hardware-accelerated GPU scheduling on",
            what: "Lets the graphics card manage its own memory and work queue instead of Windows doing it.",
            gain: "Lower latency and slightly better frame times in many games; needed for DLSS Frame Generation on NVIDIA.",
            cost: "Takes effect after a restart. On very old graphics cards Windows ignores it.",
            level: Level::Recommended,
            admin: true,
            restart: true,
            detect: |_| yes(sys::dword("HKLM", GFXDRV, "HwSchMode") == Some(2)),
            apply: |_, j| {
                sys::set_dword(j, "hags", "HKLM", GFXDRV, "HwSchMode", 2)?;
                Ok("GPU scheduling is on (after a restart)".into())
            },
        },
        Tweak {
            id: "windowed_opt",
            cat: Cat::Windows,
            title: "Optimizations for windowed games on",
            what: "Windows 11's setting that gives borderless and windowed games the same fast way of showing frames that full screen games get.",
            gain: "Lower input lag and better frame pacing in windowed / borderless games, and it unlocks Auto HDR and VRR there.",
            cost: "None for nearly everyone. A few very old DirectX 10/11 games prefer it off.",
            level: Level::Recommended,
            admin: false,
            restart: false,
            detect: |_| yes(dx_global("SwapEffectUpgradeEnable").as_deref() == Some("1")),
            apply: |_, j| {
                set_dx_global(j, "windowed_opt", "SwapEffectUpgradeEnable", "1")?;
                Ok("windowed game optimizations are on".into())
            },
        },
        Tweak {
            id: "vrr_opt",
            cat: Cat::Windows,
            title: "Variable refresh rate for all games",
            what: "Lets G-SYNC / FreeSync work in games that don't support it themselves (Windows' \"Variable refresh rate\" switch).",
            gain: "Smoother motion without tearing on screens that support VRR.",
            cost: "Does nothing on screens without VRR.",
            level: Level::Optional,
            admin: false,
            restart: false,
            detect: |_| yes(dx_global("VRROptimizeEnable").as_deref() == Some("1")),
            apply: |_, j| {
                set_dx_global(j, "vrr_opt", "VRROptimizeEnable", "1")?;
                Ok("variable refresh rate is on for all games".into())
            },
        },
        Tweak {
            id: "sticky_keys_off",
            cat: Cat::Windows,
            title: "Sticky Keys pop-up off",
            what: "Stops the \"Do you want to turn on Sticky Keys?\" window that appears when you press Shift five times (also Filter Keys and Toggle Keys shortcuts).",
            gain: "No more being thrown out of a game by an accessibility pop-up.",
            cost: "The keyboard shortcuts for these features stop working; the features themselves stay in Settings > Accessibility.",
            level: Level::Recommended,
            admin: false,
            restart: false,
            detect: |_| {
                let on = [0x3Au32, 0x32, 0x34].iter().any(|&g| sys::access_flags(g).map_or(false, |f| f & 0x4 != 0));
                yes(!on)
            },
            apply: |_, j| {
                for (g, which) in [(0x3Au32, "sticky"), (0x32, "filter"), (0x34, "toggle")] {
                    if let Some(f) = sys::access_flags(g) {
                        j.remember("sticky_keys_off", Orig::Spi { which: which.into(), values: vec![f] })?;
                        sys::set_access_flags(g, f & !0x4)?;
                    }
                }
                Ok("the accessibility shortcut pop-ups are off".into())
            },
        },
        Tweak {
            id: "mouse_accel_off",
            cat: Cat::Windows,
            title: "Mouse acceleration off",
            what: "Turns off \"Enhance pointer precision\", which makes the pointer move further when you move the mouse faster.",
            gain: "The same hand movement always turns your view by the same amount: much better aim and muscle memory.",
            cost: "The desktop pointer may feel slower at first; adjust the mouse speed in Settings if needed.",
            level: Level::Recommended,
            admin: false,
            restart: false,
            detect: |_| yes(sys::mouse()[2] == 0),
            apply: |_, j| {
                let m = sys::mouse();
                j.remember("mouse_accel_off", Orig::Spi { which: "mouse".into(), values: m.iter().map(|&v| v as u32).collect() })?;
                sys::set_mouse([0, 0, 0])?;
                Ok("mouse acceleration is off".into())
            },
        },
        Tweak {
            id: "animations_off",
            cat: Cat::Windows,
            title: "Window animations off",
            what: "Turns off the zoom animation when windows open, minimize and maximize.",
            gain: "Alt-Tab in and out of games and opening windows feel instant.",
            cost: "Windows appear without the smooth zoom effect.",
            level: Level::Optional,
            admin: false,
            restart: false,
            detect: |_| match sys::animations() {
                None => State::NotHere("couldn't read this setting".into()),
                Some(v) => yes(v == 0),
            },
            apply: |_, j| {
                let cur = sys::animations().ok_or("couldn't read this setting")?;
                j.remember("animations_off", Orig::Spi { which: "anim".into(), values: vec![cur] })?;
                sys::set_animations(0)?;
                Ok("window animations are off".into())
            },
        },
        Tweak {
            id: "transparency_off",
            cat: Cat::Windows,
            title: "Transparency effects off",
            what: "Turns off the see-through blur behind the Start menu, taskbar and windows.",
            gain: "A little less work for the graphics chip, which helps most on laptops and built-in graphics.",
            cost: "Menus look flat instead of frosted glass.",
            level: Level::Optional,
            admin: false,
            restart: false,
            detect: |_| yes(sys::dword("HKCU", PERSONALIZE, "EnableTransparency") == Some(0)),
            apply: |_, j| {
                sys::set_dword(j, "transparency_off", "HKCU", PERSONALIZE, "EnableTransparency", 0)?;
                Ok("transparency effects are off".into())
            },
        },
        // ----- Power -----
        Tweak {
            id: "power_mode_best",
            cat: Cat::Power,
            title: "Power mode: Best performance",
            what: "Windows' power mode slider set to \"Best performance\" (Settings > System > Power), so the processor boosts freely instead of saving power.",
            gain: "Higher, steadier processor speeds in games.",
            cost: "More heat and fan noise, and shorter battery life on a laptop running on battery.",
            level: Level::Recommended,
            admin: false,
            restart: false,
            detect: |_| match sys::power_mode() {
                None => State::NotHere("this PC's power plan has no power mode slider".into()),
                Some(g) => {
                    let plan = sys::active_plan().map(|p| sys::plan_name(&p).to_lowercase()).unwrap_or_default();
                    if plan.contains("performance") {
                        State::On
                    } else {
                        yes(g.text() == sys::MODE_BEST_PERFORMANCE)
                    }
                }
            },
            apply: |_, j| {
                let cur = sys::power_mode().ok_or("this PC has no power mode slider")?;
                j.remember("power_mode_best", Orig::PowerMode { guid: cur.text() })?;
                sys::set_power_mode(&Guid::parse(sys::MODE_BEST_PERFORMANCE).ok_or("bad guid")?)?;
                Ok("power mode is Best performance".into())
            },
        },
        Tweak {
            id: "perf_plan",
            cat: Cat::Power,
            title: "High-performance power plan",
            what: "Switches to Windows' Ultimate (or High) Performance power plan, which keeps the processor ready at full speed all the time.",
            gain: "Removes the last bit of power-saving delay, mostly on desktops.",
            cost: "Uses more power at idle and runs warmer. On laptops, \"Best performance\" power mode is usually the better choice.",
            level: Level::Optional,
            admin: true,
            restart: false,
            detect: |_| yes(sys::active_plan().map(|p| sys::plan_name(&p).to_lowercase().contains("performance")).unwrap_or(false)),
            apply: |_, j| {
                let cur = sys::active_plan().ok_or("could not read the power plan")?;
                j.remember("perf_plan", Orig::PowerPlan { guid: cur.text() })?;
                let g = sys::add_ultimate_plan()?;
                sys::set_plan(&g)?;
                Ok(format!("power plan is now {}", sys::plan_name(&g)))
            },
        },
        Tweak {
            id: "power_throttling_off",
            cat: Cat::Power,
            title: "Power throttling off",
            what: "Stops Windows from slowing down programs it thinks are in the background to save power.",
            gain: "Game launchers, voice chat and streaming tools keep full speed while a game has focus.",
            cost: "Slightly shorter battery life on laptops.",
            level: Level::Optional,
            admin: true,
            restart: true,
            detect: |_| yes(sys::dword("HKLM", THROTTLE, "PowerThrottlingOff") == Some(1)),
            apply: |_, j| {
                sys::set_dword(j, "power_throttling_off", "HKLM", THROTTLE, "PowerThrottlingOff", 1)?;
                Ok("power throttling is off (after a restart)".into())
            },
        },
        Tweak {
            id: "usb_suspend_off",
            cat: Cat::Power,
            title: "USB devices never fall asleep (plugged in)",
            what: "USB selective suspend lets Windows put idle USB devices to sleep. While plugged in, this keeps controllers, mice, headsets and wheels awake.",
            gain: "Stops controllers and mice dropping out or lagging after sitting idle for a while.",
            cost: "None while plugged in. The battery setting is not changed.",
            level: Level::Recommended,
            admin: false,
            restart: false,
            detect: |_| pv_detect(sys::SUB_USB, sys::SET_USB_SUSPEND, 0),
            apply: |_, j| {
                sys::set_power_value(j, "usb_suspend_off", sys::SUB_USB, sys::SET_USB_SUSPEND, 0)?;
                Ok("USB devices stay awake while plugged in".into())
            },
        },
        Tweak {
            id: "wifi_max_perf",
            cat: Cat::Power,
            title: "Wi-Fi at full speed (plugged in)",
            what: "Sets the wireless adapter's power saving to \"Maximum Performance\" while plugged in, so it never dozes between packets.",
            gain: "Steadier ping and fewer lag spikes in online games on Wi-Fi.",
            cost: "None while plugged in. The battery setting is not changed.",
            level: Level::Recommended,
            admin: false,
            restart: false,
            detect: |_| pv_detect(sys::SUB_WIFI, sys::SET_WIFI_POWER, 0),
            apply: |_, j| {
                sys::set_power_value(j, "wifi_max_perf", sys::SUB_WIFI, sys::SET_WIFI_POWER, 0)?;
                Ok("Wi-Fi runs at full speed while plugged in".into())
            },
        },
        Tweak {
            id: "pcie_aspm_off",
            cat: Cat::Power,
            title: "PCI Express power saving off (plugged in)",
            what: "Link State Power Management lets the graphics card and other PCI Express devices drop into low-power states. This switches it off while plugged in.",
            gain: "Some PCs see fewer micro-stutters and latency spikes. Results differ between PCs.",
            cost: "A little more power use while plugged in. The battery setting is not changed.",
            level: Level::Optional,
            admin: false,
            restart: false,
            detect: |_| pv_detect(sys::SUB_PCIE, sys::SET_PCIE_ASPM, 0),
            apply: |_, j| {
                sys::set_power_value(j, "pcie_aspm_off", sys::SUB_PCIE, sys::SET_PCIE_ASPM, 0)?;
                Ok("PCI Express power saving is off while plugged in".into())
            },
        },
        // ----- Graphics -----
        Tweak {
            id: "max_refresh",
            cat: Cat::Graphics,
            title: "Every screen at its highest refresh rate",
            what: "Many gaming screens come set to 60 Hz even though they can do 120, 144 or more. This sets each screen to the fastest refresh rate it supports, keeping your resolution.",
            gain: "Smoother motion and lower input lag: often the single biggest improvement you can feel.",
            cost: "None. The screen may go black for a second while it switches.",
            level: Level::Recommended,
            admin: false,
            restart: false,
            detect: |ctx| {
                if ctx.screens.is_empty() {
                    return State::NotHere("no screens found".into());
                }
                let slow: Vec<String> = ctx.screens.iter().filter(|s| s.current.hz < s.best.hz).map(|s| format!("{}: {} Hz, can do {} Hz", s.name, s.current.hz, s.best.hz)).collect();
                if slow.is_empty() {
                    State::On
                } else if slow.len() < ctx.screens.len() {
                    State::Partial(slow.join("; "))
                } else {
                    State::Off
                }
            },
            apply: |ctx, j| {
                let mut done = Vec::new();
                for s in ctx.screens.iter().filter(|s| s.current.hz < s.best.hz) {
                    j.remember("max_refresh", Orig::Display { device: s.device.clone(), width: s.current.width, height: s.current.height, hz: s.current.hz, bits: s.current.bits })?;
                    display::set_mode(&s.device, s.best)?;
                    done.push(format!("{}: {} → {} Hz", s.name, s.current.hz, s.best.hz));
                }
                Ok(if done.is_empty() { "every screen already runs at its fastest".into() } else { done.join(", ") })
            },
        },
        Tweak {
            id: "games_fast_gpu",
            cat: Cat::Graphics,
            title: "Games use the fast graphics chip",
            what: "On PCs with two graphics chips (most gaming laptops), tells Windows to run each installed game on the powerful one instead of the power-saving one.",
            gain: "Avoids games accidentally running on built-in graphics at a fraction of the speed.",
            cost: "None while plugged in. Games use more battery, as they should.",
            level: Level::Recommended,
            admin: false,
            restart: false,
            detect: |ctx| {
                if !ctx.hybrid {
                    return State::NotHere("this PC has one graphics chip, so games already use it".into());
                }
                let exes: Vec<&String> = ctx.games.iter().flat_map(|g| g.exes.iter()).collect();
                if exes.is_empty() {
                    return State::NotHere("no Steam, Epic or Xbox games found".into());
                }
                let set = exes.iter().filter(|e| sys::string("HKCU", DXPREF, e).map_or(false, |v| v.contains("GpuPreference=2"))).count();
                if set == exes.len() {
                    State::On
                } else if set > 0 {
                    State::Partial(format!("{set} of {} game programs are set", exes.len()))
                } else {
                    State::Off
                }
            },
            apply: |ctx, j| {
                let mut n = 0;
                for g in &ctx.games {
                    for e in &g.exes {
                        if !sys::string("HKCU", DXPREF, e).map_or(false, |v| v.contains("GpuPreference=2")) {
                            // Windows keeps its own notes in the same value (e.g. "AppStatus=4;"): add to them, never replace
                            set_kv(j, "games_fast_gpu", "HKCU", DXPREF, e, "GpuPreference", "2")?;
                            n += 1;
                        }
                    }
                }
                Ok(format!("{n} game programs set to the fast graphics chip ({} games)", ctx.games.len()))
            },
        },
        Tweak {
            id: "nv_max_perf",
            cat: Cat::Graphics,
            title: "NVIDIA: prefer maximum performance",
            what: "NVIDIA Control Panel > Power management mode: \"Prefer maximum performance\" for all games.",
            gain: "The graphics card stays at full clock speeds instead of dropping between frames, which removes some stutter.",
            cost: "The card runs a bit warmer while a game is open. The desktop is not affected.",
            level: Level::Recommended,
            admin: true,
            restart: false,
            detect: |ctx| nv_detect(ctx, nvidia::POWER_MODE, 1),
            apply: |_, j| {
                nv_apply("nv_max_perf", j, nvidia::POWER_MODE, 1)?;
                Ok("NVIDIA power management: prefer maximum performance".into())
            },
        },
        Tweak {
            id: "nv_low_latency",
            cat: Cat::Graphics,
            title: "NVIDIA: low latency mode",
            what: "NVIDIA Control Panel > Low Latency Mode \"On\": the processor prepares at most one frame ahead of the graphics card.",
            gain: "Less delay between your click and the screen, especially when the graphics card is the limit.",
            cost: "In a few processor-limited games the frame rate can dip slightly. Games with NVIDIA Reflex use their own setting instead.",
            level: Level::Recommended,
            admin: true,
            restart: false,
            detect: |ctx| nv_detect(ctx, nvidia::PRERENDER, 1),
            apply: |_, j| {
                nv_apply("nv_low_latency", j, nvidia::PRERENDER, 1)?;
                Ok("NVIDIA low latency mode is on".into())
            },
        },
        Tweak {
            id: "nv_shader_cache",
            cat: Cat::Graphics,
            title: "NVIDIA: unlimited shader cache",
            what: "NVIDIA Control Panel > Shader Cache Size: \"Unlimited\", so compiled shaders are kept instead of being thrown away when the cache fills up.",
            gain: "Fewer stutters from shaders being rebuilt, especially in big modern games.",
            cost: "The cache can grow to several gigabytes on disk (SpaceMaster can clear it any time).",
            level: Level::Optional,
            admin: true,
            restart: false,
            detect: |ctx| nv_detect(ctx, nvidia::SHADER_CACHE_SIZE, 0xFFFF_FFFF),
            apply: |_, j| {
                nv_apply("nv_shader_cache", j, nvidia::SHADER_CACHE_SIZE, 0xFFFF_FFFF)?;
                Ok("NVIDIA shader cache is unlimited".into())
            },
        },
        Tweak {
            id: "nv_tex_perf",
            cat: Cat::Graphics,
            title: "NVIDIA: texture filtering for performance",
            what: "NVIDIA Control Panel > Texture filtering - Quality: \"High performance\".",
            gain: "A few extra frames per second on slower cards.",
            cost: "Textures far away can look slightly less sharp.",
            level: Level::Optional,
            admin: true,
            restart: false,
            detect: |ctx| nv_detect(ctx, nvidia::TEX_QUALITY, 0x14),
            apply: |_, j| {
                nv_apply("nv_tex_perf", j, nvidia::TEX_QUALITY, 0x14)?;
                Ok("NVIDIA texture filtering: high performance".into())
            },
        },
        // ----- Background -----
        Tweak {
            id: "do_no_upload",
            cat: Cat::Background,
            title: "Stop sharing Windows updates with other PCs",
            what: "Delivery Optimization: Windows normally uploads pieces of updates to other PCs. This keeps downloads but stops the uploading.",
            gain: "Your internet upload stays free for games and voice chat.",
            cost: "None for you. Updates still download normally from Microsoft.",
            level: Level::Recommended,
            admin: true,
            restart: false,
            detect: |_| {
                if !sys::can_read("HKU", DO_SETTINGS) {
                    return State::Unknown("Windows only lets administrators check this one".into());
                }
                yes(sys::dword("HKU", DO_SETTINGS, "DownloadMode") == Some(0))
            },
            apply: |_, j| {
                sys::set_dword(j, "do_no_upload", "HKU", DO_SETTINGS, "DownloadMode", 0)?;
                Ok("Windows no longer uploads updates to other PCs".into())
            },
        },
        Tweak {
            id: "background_apps_off",
            cat: Cat::Background,
            title: "Store apps don't run in the background",
            what: "Stops Microsoft Store apps from running in the background when you're not using them.",
            gain: "A little less background activity and memory use.",
            cost: "Store apps can't update live content or send some notifications until you open them.",
            level: Level::Optional,
            admin: false,
            restart: false,
            detect: |_| yes(sys::dword("HKCU", BGAPPS, "GlobalUserDisabled") == Some(1)),
            apply: |_, j| {
                sys::set_dword(j, "background_apps_off", "HKCU", BGAPPS, "GlobalUserDisabled", 1)?;
                sys::set_dword(j, "background_apps_off", "HKCU", SEARCH, "BackgroundAppGlobalToggle", 0)?;
                Ok("Store apps no longer run in the background".into())
            },
        },
        Tweak {
            id: "edge_background_off",
            cat: Cat::Background,
            title: "Microsoft Edge doesn't run when closed",
            what: "Switches off Edge's \"Startup boost\" and \"Continue running background apps\", which keep Edge processes running even when no Edge window is open (Microsoft's own browser policies).",
            gain: "Frees the memory and processor time those hidden Edge processes use.",
            cost: "Edge opens a moment slower, and its settings page says it is \"managed by your organization\" (that's how Windows marks these policies).",
            level: Level::Optional,
            admin: true,
            restart: false,
            detect: |_| {
                if !edge_installed() {
                    return State::NotHere("Microsoft Edge isn't installed".into());
                }
                yes(sys::dword("HKLM", EDGE_POLICY, "StartupBoostEnabled") == Some(0) && sys::dword("HKLM", EDGE_POLICY, "BackgroundModeEnabled") == Some(0))
            },
            apply: |_, j| {
                sys::set_dword(j, "edge_background_off", "HKLM", EDGE_POLICY, "StartupBoostEnabled", 0)?;
                sys::set_dword(j, "edge_background_off", "HKLM", EDGE_POLICY, "BackgroundModeEnabled", 0)?;
                Ok("Edge no longer runs in the background".into())
            },
        },
        Tweak {
            id: "diagtrack_off",
            cat: Cat::Background,
            title: "Telemetry service off",
            what: "Switches off \"Connected User Experiences and Telemetry\" (DiagTrack), the service that collects and sends usage data to Microsoft.",
            gain: "One less service waking up and writing to disk while you play. The effect on frame rate is small.",
            cost: "None for gaming. Some Windows feedback features stop sending data.",
            level: Level::Optional,
            admin: true,
            restart: false,
            detect: |_| svc_detect("DiagTrack", true),
            apply: |_, j| {
                sys::set_service(j, "diagtrack_off", "DiagTrack", 4)?;
                Ok("the telemetry service is off".into())
            },
        },
        Tweak {
            id: "sysmain_off",
            cat: Cat::Background,
            title: "SysMain (Superfetch) off",
            what: "Stops SysMain, which preloads apps you use often into memory.",
            gain: "Some players see less disk and memory activity during games. Results differ between PCs.",
            cost: "Apps may open a little slower, mostly on PCs with a hard disk instead of an SSD.",
            level: Level::Optional,
            admin: true,
            restart: false,
            detect: |_| svc_detect("SysMain", true),
            apply: |_, j| {
                sys::set_service(j, "sysmain_off", "SysMain", 4)?;
                Ok("SysMain is off".into())
            },
        },
        Tweak {
            id: "search_index_off",
            cat: Cat::Background,
            title: "Search indexing off",
            what: "Stops Windows Search from constantly indexing your files in the background.",
            gain: "No indexing bursts of disk activity during games.",
            cost: "Searching for files from Start or File Explorer gets slow. Searching for apps and settings still works.",
            level: Level::Optional,
            admin: true,
            restart: false,
            detect: |_| svc_detect("WSearch", true),
            apply: |_, j| {
                sys::set_service(j, "search_index_off", "WSearch", 4)?;
                Ok("search indexing is off".into())
            },
        },
        Tweak {
            id: "net_throttle_off",
            cat: Cat::Background,
            title: "Network throttling off",
            what: "Windows slows network traffic down a little while sound or video plays. This removes that limit and reserves less processor time for background media.",
            gain: "A small benefit when you play music or stream while gaming online.",
            cost: "None. The measured effect is small on most PCs.",
            level: Level::Optional,
            admin: true,
            restart: true,
            detect: |_| yes(sys::dword("HKLM", MMPROFILE, "NetworkThrottlingIndex") == Some(0xFFFF_FFFF)),
            apply: |_, j| {
                sys::set_dword(j, "net_throttle_off", "HKLM", MMPROFILE, "NetworkThrottlingIndex", 0xFFFF_FFFF)?;
                sys::set_dword(j, "net_throttle_off", "HKLM", MMPROFILE, "SystemResponsiveness", 10)?;
                Ok("network throttling is off (after a restart)".into())
            },
        },
        // ----- Repairs (health checks) -----
        Tweak {
            id: "pagefile_on",
            cat: Cat::Repair,
            title: "Page file is on",
            what: "Some \"tweak\" guides tell people to switch off Windows' page file. Without it, games that need a lot of memory crash or refuse to start. This makes sure Windows manages it automatically.",
            gain: "No out-of-memory crashes in big games, even when the RAM is full.",
            cost: "Uses some disk space, which Windows sizes itself. Takes effect after a restart.",
            level: Level::Recommended,
            admin: true,
            restart: true,
            detect: |_| match paging_files() {
                None => State::On, // Windows default: managed automatically
                Some(v) => yes(!v.is_empty()),
            },
            apply: |_, j| {
                let bytes: Vec<u8> = "?:\\pagefile.sys\0\0".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
                sys::set(j, "pagefile_on", "HKLM", MEMMGMT, "PagingFiles", 7, &bytes)?;
                Ok("the page file is managed by Windows again (after a restart)".into())
            },
        },
        Tweak {
            id: "trim_on",
            cat: Cat::Repair,
            title: "SSD TRIM is on",
            what: "TRIM lets Windows tell an SSD which space is free, which keeps it fast. Some old tweak tools switch it off.",
            gain: "Keeps game loading and installs fast as the SSD fills up.",
            cost: "None. It is Windows' default.",
            level: Level::Recommended,
            admin: true,
            restart: false,
            detect: |_| yes(sys::dword("HKLM", FILESYS, "DisableDeleteNotification").unwrap_or(0) == 0),
            apply: |_, j| {
                sys::set_dword(j, "trim_on", "HKLM", FILESYS, "DisableDeleteNotification", 0)?;
                Ok("SSD TRIM is on".into())
            },
        },
        // ----- Advanced -----
        Tweak {
            id: "memory_integrity_off",
            cat: Cat::Advanced,
            title: "Memory integrity off",
            what: "Core isolation > Memory integrity: a security feature that runs part of Windows in a protected virtual machine. Microsoft confirms it can lower gaming performance on some PCs.",
            gain: "Some games run a few percent faster, mostly on older processors.",
            cost: "Lowers your PC's protection against some kinds of malware and cheats that load drivers. Some anti-cheat systems require it on. Takes effect after a restart.",
            level: Level::Advanced,
            admin: true,
            restart: true,
            detect: |_| match sys::dword("HKLM", HVCI, "Enabled") {
                None => State::On,
                Some(v) => yes(v == 0),
            },
            apply: |_, j| {
                sys::set_dword(j, "memory_integrity_off", "HKLM", HVCI, "Enabled", 0)?;
                Ok("memory integrity is off (after a restart)".into())
            },
        },
    ]
}

/// Put back everything one change did, newest first, from the journal.
pub fn undo(id: &str, j: &mut Journal) -> Result<String, String> {
    let entries = j.of(id);
    if entries.is_empty() {
        return Err("nothing to undo: FrameMaster didn't change this".into());
    }
    let mut done: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut nv: Option<Nv> = None;
    for e in entries.iter().rev() {
        let r: Result<(), String> = match &e.orig {
            Orig::Reg { hive, path, name, value } => sys::restore_reg(hive, path, name, value),
            Orig::Service { name, start, delayed } => sys::change_service(name, *start, Some(*delayed), false),
            Orig::PowerPlan { guid } => Guid::parse(guid).ok_or_else(|| "bad plan".to_string()).and_then(|g| sys::set_plan(&g)),
            Orig::PowerValue { scheme, sub, setting, value } => Guid::parse(scheme).ok_or_else(|| "bad plan".to_string()).and_then(|g| sys::write_power_value(&g, sub, setting, *value)),
            Orig::PowerMode { guid } => Guid::parse(guid).ok_or_else(|| "bad mode".to_string()).and_then(|g| sys::set_power_mode(&g)),
            Orig::Display { device, width, height, hz, bits } => display::set_mode(device, display::Mode { width: *width, height: *height, hz: *hz, bits: *bits }),
            Orig::Nvidia { id, value } => {
                if nv.is_none() {
                    nv = Nv::open().ok();
                }
                match &nv {
                    None => Err("could not open the NVIDIA settings".into()),
                    Some(n) => match value {
                        Some(v) => n.set(*id, *v),
                        None => n.reset(*id),
                    },
                }
            }
            Orig::Spi { which, values } => match which.as_str() {
                "mouse" if values.len() == 3 => sys::set_mouse([values[0] as i32, values[1] as i32, values[2] as i32]),
                "sticky" => sys::set_access_flags(0x3A, values.first().copied().unwrap_or(0)),
                "filter" => sys::set_access_flags(0x32, values.first().copied().unwrap_or(0)),
                "toggle" => sys::set_access_flags(0x34, values.first().copied().unwrap_or(0)),
                "anim" => sys::set_animations(values.first().copied().unwrap_or(1)),
                _ => Err("unknown setting".into()),
            },
            Orig::Kv { hive, path, name, key, value, existed } => {
                let cur = sys::string(hive, path, name).unwrap_or_default();
                let next = match value {
                    Some(v) => merge_kv(&cur, key, v),
                    None => remove_kv(&cur, key),
                };
                if next.is_empty() && !existed {
                    sys::remove_value(hive, path, name)
                } else {
                    sys::put_string(hive, path, name, &next)
                }
            }
        };
        match r {
            Ok(()) => done.push(e.orig.key()),
            Err(x) => errors.push(x),
        }
    }
    if let Some(n) = &nv {
        if let Err(x) = n.save() {
            errors.push(x);
            done.retain(|k| !k.starts_with("nv|"));
        }
    }
    j.forget(id, &done)?;
    if errors.is_empty() {
        Ok("put back the way it was".into())
    } else {
        Err(format!("partly undone: {}", errors.join("; ")))
    }
}

/// Undo a change made from the Startup apps page (its id starts with "startup:").
pub fn undo_any(id: &str, j: &mut Journal) -> Result<String, String> {
    undo(id, j)
}

/// Used by the report and the window: state of every change.
pub fn states(ctx: &Ctx) -> Vec<(&'static str, State)> {
    all().iter().map(|t| (t.id, (t.detect)(ctx))).collect()
}

/// For the self-test: the current NVIDIA values (read-only).
pub fn nvidia_snapshot() -> Vec<(u32, Option<u32>)> {
    [nvidia::POWER_MODE, nvidia::PRERENDER, nvidia::SHADER_CACHE_SIZE, nvidia::TEX_QUALITY].iter().map(|&id| (id, nv_get(id))).collect()
}
