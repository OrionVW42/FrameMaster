//! Self-test and read-only report. The self-test only ever WRITES to its own test registry key
//! (HKCU\Software\FrameMasterSelfTest) and its own journal file; real settings are only read.
use crate::journal::{Journal, Orig};
use crate::sys::{self, Guid};
use crate::tweaks::{self, remove_kv, Ctx, State};

const TEST_KEY: &str = "Software\\FrameMasterSelfTest";

pub fn self_test(log_file: &str) -> bool {
    let log = std::cell::RefCell::new(String::new());
    let fail = std::cell::Cell::new(0);
    let check = |ok: bool, what: &str| {
        *log.borrow_mut() += &format!("{}  {}\n", if ok { "PASS" } else { "FAIL" }, what);
        if !ok {
            fail.set(fail.get() + 1);
        }
    };
    let tmp = std::env::temp_dir().join(format!("framemaster-selftest-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);
    let jpath = tmp.join("undo.txt").to_string_lossy().to_string();

    // 1. the journal writes and reads back every kind of record exactly
    {
        let mut j = Journal::load_from(&jpath);
        let recs = vec![
            Orig::Reg { hive: "HKCU".into(), path: "A\\B\tC".into(), name: "Na\\me".into(), value: Some((4, vec![1, 0, 0, 0])) },
            Orig::Reg { hive: "HKLM".into(), path: "X".into(), name: "Y".into(), value: None },
            Orig::Service { name: "SysMain".into(), start: 2, delayed: true },
            Orig::PowerPlan { guid: sys::PLAN_BALANCED.into() },
            Orig::PowerMode { guid: sys::MODE_BALANCED.into() },
            Orig::PowerValue { scheme: sys::PLAN_BALANCED.into(), sub: sys::SUB_PCIE.into(), setting: sys::SET_PCIE_ASPM.into(), value: 2 },
            Orig::Display { device: "\\\\.\\DISPLAY1".into(), width: 1920, height: 1080, hz: 60, bits: 32 },
            Orig::Nvidia { id: 0x1057EB71, value: Some(5) },
            Orig::Nvidia { id: 0x007BA09E, value: None },
            Orig::Spi { which: "mouse".into(), values: vec![6, 10, 1] },
            Orig::Kv { hive: "HKCU".into(), path: "P".into(), name: "N".into(), key: "SwapEffectUpgradeEnable".into(), value: Some("0".into()), existed: true },
            Orig::Kv { hive: "HKCU".into(), path: "P".into(), name: "N".into(), key: "VRROptimizeEnable".into(), value: None, existed: false },
        ];
        for (k, r) in recs.iter().enumerate() {
            let _ = j.remember(&format!("t{k}"), r.clone());
        }
        let back = Journal::load_from(&jpath);
        check(back.entries.len() == recs.len() && back.entries.iter().zip(&recs).all(|(a, b)| &a.orig == b), "journal: every kind of record is saved and read back exactly");
        let mut j2 = Journal::load_from(&jpath);
        let _ = j2.remember("t0", Orig::Reg { hive: "HKCU".into(), path: "A\\B\tC".into(), name: "Na\\me".into(), value: Some((4, vec![9, 9, 9, 9])) });
        check(Journal::load_from(&jpath).entries[0].orig == recs[0], "journal: applying twice never overwrites the first original");
    }

    // 2. registry change + undo, on the test key only
    {
        let _ = std::fs::remove_file(&jpath);
        let mut j = Journal::load_from(&jpath);
        let _ = sys::hive("HKCU").delete_subkey_all(TEST_KEY);
        let r = sys::set_dword(&mut j, "selftest", "HKCU", TEST_KEY, "Fresh", 7);
        check(r.is_ok() && sys::dword("HKCU", TEST_KEY, "Fresh") == Some(7), "registry: a new value is written");
        let _ = sys::set_string(&mut j, "selftest", "HKCU", TEST_KEY, "Text", "first");
        let mut j_b = Journal::load_from(&jpath);
        let _ = sys::set_string(&mut j_b, "selftest2", "HKCU", TEST_KEY, "Text", "second");
        check(sys::string("HKCU", TEST_KEY, "Text").as_deref() == Some("second"), "registry: an existing value is changed");
        let u2 = tweaks::undo("selftest2", &mut j_b);
        check(u2.is_ok() && sys::string("HKCU", TEST_KEY, "Text").as_deref() == Some("first"), "undo: a changed value gets its original back");
        let mut j_c = Journal::load_from(&jpath);
        let u = tweaks::undo("selftest", &mut j_c);
        check(u.is_ok() && sys::dword("HKCU", TEST_KEY, "Fresh").is_none() && sys::string("HKCU", TEST_KEY, "Text").is_none(), "undo: values that didn't exist before are removed again");
        check(!Journal::load_from(&jpath).has("selftest"), "undo: the journal forgets what was undone");
        check(tweaks::undo("never-applied", &mut j_c).is_err(), "undo: something never changed can't be 'undone'");
        let _ = sys::hive("HKCU").delete_subkey_all(TEST_KEY);
    }

    // 3. pure helpers
    check(tweaks::merge_kv("SwapEffectUpgradeEnable=0;VRROptimizeEnable=1;", "SwapEffectUpgradeEnable", "1") == "SwapEffectUpgradeEnable=1;VRROptimizeEnable=1;", "windowed games: other DirectX settings are kept");
    check(tweaks::merge_kv("", "VRROptimizeEnable", "1") == "VRROptimizeEnable=1;", "windowed games: works when nothing was set");
    check(tweaks::remove_kv("SwapEffectUpgradeEnable=1;VRROptimizeEnable=1;", "VRROptimizeEnable") == "SwapEffectUpgradeEnable=1;", "windowed games: undoing one switch keeps the other");
    check(Guid::parse(sys::MODE_BEST_PERFORMANCE).map(|g| g.text()).as_deref() == Some(sys::MODE_BEST_PERFORMANCE), "power: GUIDs read and write correctly");

    // 4. reading the real settings (nothing is changed)
    let ctx = Ctx::gather();
    check(!ctx.pc.cpu.is_empty(), &format!("pc: processor found ({})", ctx.pc.cpu));
    check(!ctx.pc.gpus.is_empty(), &format!("pc: graphics found ({})", ctx.pc.gpus.iter().map(|g| g.name.clone()).collect::<Vec<_>>().join(", ")));
    check(!ctx.screens.is_empty() && ctx.screens.iter().all(|s| s.current.hz > 0 && s.best.hz >= s.current.hz), &format!(
        "display: screens and refresh rates read ({})",
        ctx.screens.iter().map(|s| format!("{} {}x{} {} Hz, best {} Hz", s.name, s.current.width, s.current.height, s.current.hz, s.best.hz)).collect::<Vec<_>>().join("; ")
    ));
    check(sys::active_plan().is_some(), &format!("power: active plan read ({})", sys::active_plan().map(|g| sys::plan_name(&g)).unwrap_or_default()));
    check(sys::service("DiagTrack").is_some() || sys::service("SysMain").is_some(), "services: start types read");
    if ctx.nvidia {
        let snap = tweaks::nvidia_snapshot();
        // "not found" (-160) just means the setting is at the driver's default; the driver must answer every read
        let answered = crate::nvidia::Nv::open().map(|nv| [crate::nvidia::POWER_MODE, crate::nvidia::PRERENDER].iter().all(|&id| { let p = nv.probe(id); p.contains("code 0,") || p.contains("code -160,") })).unwrap_or(false);
        check(answered, &format!("nvidia: driver settings read ({})", snap.iter().map(|(id, v)| format!("{id:08x}={}", v.map_or("default".to_string(), |x| format!("{x:#x}")))).collect::<Vec<_>>().join(", ")));
    } else {
        *log.borrow_mut() += "SKIP  nvidia: no NVIDIA graphics on this PC\n";
    }
    *log.borrow_mut() += &format!("INFO  games found: {} ({})\n", ctx.games.len(), ctx.games.iter().take(12).map(|g| format!("{} [{}]", g.name, g.store)).collect::<Vec<_>>().join(", "));
    *log.borrow_mut() += &format!("INFO  startup apps found: {}\n", crate::startup::list().len());
    let before: Vec<(String, u32)> = ctx.screens.iter().map(|s| (s.device.clone(), s.current.hz)).collect();
    let states = tweaks::states(&ctx);
    check(states.len() == tweaks::all().len(), "changes: every change reports its state");
    let after: Vec<(String, u32)> = crate::display::screens().iter().map(|s| (s.device.clone(), s.current.hz)).collect();
    check(before == after, "read-only: checking the changes altered nothing on the screens");
    let _ = std::fs::remove_dir_all(&tmp);
    let fails = fail.get();
    *log.borrow_mut() += &format!("\n{}\n", if fails == 0 { "ALL PASSED".to_string() } else { format!("{fails} FAILED") });
    let _ = std::fs::write(log_file, log.borrow().as_str());
    fails == 0
}

/// Read-only report of the PC and every change's current state.
pub fn report(file: &str) {
    let ctx = Ctx::gather();
    let mut s = format!("FrameMaster {} report  admin={}\n", env!("CARGO_PKG_VERSION"), ctx.admin);
    s += &format!("CPU: {}\nRAM: {:.0} GB\n{}\nLaptop: {}\n", ctx.pc.cpu, ctx.pc.ram_gb, ctx.pc.windows, ctx.pc.laptop);
    for g in &ctx.pc.gpus {
        s += &format!("GPU: {} ({})\n", g.name, g.vendor);
    }
    for sc in &ctx.screens {
        s += &format!("Screen: {} {}x{} at {} Hz (best {} Hz, native {}x{})\n", sc.name, sc.current.width, sc.current.height, sc.current.hz, sc.best.hz, sc.native.0, sc.native.1);
    }
    s += &format!("Games: {}\n", ctx.games.len());
    for g in &ctx.games {
        s += &format!("  {} [{}] {} program(s)\n", g.name, g.store, g.exes.len());
    }
    s += "\n";
    for t in tweaks::all() {
        let st = match (t.detect)(&ctx) {
            State::On => "ON ".to_string(),
            State::Off => "off".to_string(),
            State::Partial(x) => format!("partly: {x}"),
            State::NotHere(x) => format!("n/a: {x}"),
            State::Unknown(x) => format!("unknown: {x}"),
        };
        s += &format!("[{:?}] {:<12} {:<45} {}\n", t.cat, format!("{:?}", t.level), t.title, st);
    }
    let _ = std::fs::write(file, s);
}

/// Apply then immediately undo real changes that don't need administrator rights, checking each one
/// switches on and that afterwards every original value is back exactly. Uses its own temporary journal.
pub fn round_trip(log_file: &str) -> bool {
    let ids = ["game_dvr_off", "windowed_opt", "vrr_opt", "games_fast_gpu", "power_mode_best", "transparency_off", "mouse_accel_off", "animations_off", "usb_suspend_off", "wifi_max_perf", "pcie_aspm_off"];
    let ctx = Ctx::gather();
    let tmp = std::env::temp_dir().join(format!("framemaster-roundtrip-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut j = Journal::load_from(&tmp.to_string_lossy());
    let mut log = String::new();
    let mut fail = 0;
    let all = tweaks::all();
    for id in ids {
        let Some(t) = all.iter().find(|t| t.id == id) else { continue };
        let before = (t.detect)(&ctx);
        if matches!(before, State::NotHere(_)) {
            log += &format!("SKIP  {id}: not on this PC\n");
            continue;
        }
        if before == State::On {
            log += &format!("SKIP  {id}: already on, nothing to test\n");
            continue;
        }
        // snapshot the exact values this change will touch: apply into the journal, read the originals from it
        let applied = (t.apply)(&ctx, &mut j);
        let after = (t.detect)(&ctx);
        let saved: Vec<Orig> = j.of(id).into_iter().map(|e| e.orig).collect();
        let undone = tweaks::undo(id, &mut j);
        let back = (t.detect)(&ctx);
        // every saved original must now be in place again
        let exact = saved.iter().all(|o| match o {
            Orig::Reg { hive, path, name, value } => &sys::read(hive, path, name) == value,
            Orig::Kv { hive, path, name, key, value, existed } => {
                if !existed && value.is_none() && sys::string(hive, path, name).is_some() && sys::string(hive, path, name).as_deref() != Some("") {
                    return false;
                }
                if !existed && sys::read(hive, path, name).is_some() && value.is_none() && remove_kv(&sys::string(hive, path, name).unwrap_or_default(), key).is_empty() {
                    return false; // a value that didn't exist must be gone again, not left empty
                }
                let cur = sys::string(hive, path, name).unwrap_or_default();
                let now = cur.split(';').filter_map(|kv| kv.split_once('=')).find(|(k, _)| k.trim().eq_ignore_ascii_case(key)).map(|(_, v)| v.trim().to_string());
                &now == value
            }
            Orig::PowerMode { guid } => sys::power_mode().map(|g| g.text()).as_deref() == Some(guid.as_str()),
            Orig::Spi { which, values } if which == "mouse" => sys::mouse().iter().map(|&v| v as u32).collect::<Vec<_>>() == *values,
            Orig::Spi { which, values } if which == "anim" => sys::animations().map(|v| vec![v]).as_ref() == Some(values),
            Orig::PowerValue { scheme, sub, setting, value } => Guid::parse(scheme).and_then(|g| sys::power_value_in(&g, sub, setting)) == Some(*value),
            _ => true,
        });
        let ok = applied.is_ok() && after == State::On && undone.is_ok() && back == before && exact;
        if !ok {
            fail += 1;
        }
        log += &format!(
            "{}  {id}: before {:?} -> applied {:?} ({}) -> undone {:?} ({}), {} originals exactly restored: {}\n",
            if ok { "PASS" } else { "FAIL" },
            before,
            after,
            applied.unwrap_or_else(|e| e),
            back,
            undone.unwrap_or_else(|e| e),
            saved.len(),
            exact
        );
    }
    let _ = std::fs::remove_file(&tmp);
    log += &format!("\n{}\n", if fail == 0 { "ALL PASSED".to_string() } else { format!("{fail} FAILED") });
    let _ = std::fs::write(log_file, log);
    fail == 0
}
