#![windows_subsystem = "windows"]
//! FrameMaster: a safe Windows gaming tune-up. Every change is explained, recorded and can be undone.
mod check;
mod display;
mod games;
mod journal;
mod nvidia;
mod startup;
mod sys;
mod theme;
mod tweaks;
mod ui;
mod update;
mod win;

use eframe::egui;
use std::sync::Arc;

const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");

fn logo_icon() -> Option<egui::IconData> {
    let mut dec = png::Decoder::new(LOGO_PNG);
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).ok()?;
    let px = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => px.to_vec(),
        png::ColorType::Rgb => px.chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        _ => return None,
    };
    Some(egui::IconData { rgba, width: info.width, height: info.height })
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn page_from(name: &str) -> ui::Page {
    use tweaks::Cat::*;
    match name.to_lowercase().as_str() {
        "windows" => ui::Page::Cat(Windows),
        "power" => ui::Page::Cat(Power),
        "graphics" => ui::Page::Cat(Graphics),
        "background" => ui::Page::Cat(Background),
        "repair" | "repairs" => ui::Page::Cat(Repair),
        "advanced" => ui::Page::Cat(Advanced),
        "startup" => ui::Page::Startup,
        "changes" => ui::Page::Changes,
        "settings" => ui::Page::Settings,
        _ => ui::Page::Overview,
    }
}

/// Removes the installed copy. The changes FrameMaster made stay (they are ordinary Windows settings);
/// the user is told so and can undo them from the app first.
fn uninstall(quiet: bool) {
    use winreg::enums::HKEY_CURRENT_USER;
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let expected = format!("{local}\\Programs\\FrameMaster");
    let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_string_lossy().to_string())).unwrap_or_default();
    if !quiet {
        let changed = !journal::Journal::load().entries.is_empty();
        let msg = if changed {
            "Remove FrameMaster from this PC?\n\nThe settings it changed stay as they are. To put them back first, open FrameMaster > Changes & undo > Undo everything, then uninstall."
        } else {
            "Remove FrameMaster from this PC?"
        };
        if win::message_box(msg, "FrameMaster", 0x4 | 0x20) != 6 {
            return;
        }
    }
    for lnk in [format!("{}\\FrameMaster.lnk", win::shell_folder(0x02)), format!("{}\\FrameMaster.lnk", win::shell_folder(0x10))] {
        let _ = std::fs::remove_file(lnk);
    }
    let _ = winreg::RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\FrameMaster");
    if !local.is_empty() && win::eq_ic(dir.trim_end_matches('\\'), &expected) {
        if let Ok(me) = std::env::current_exe() {
            let parked = std::env::temp_dir().join(format!("FrameMaster-removed-{}.tmp", std::process::id()));
            let _ = std::fs::rename(&me, &parked);
        }
        let _ = std::env::set_current_dir(std::env::temp_dir());
        let _ = std::fs::remove_dir_all(&expected);
    }
    if !quiet {
        win::message_box("FrameMaster has been removed.", "FrameMaster", 0x40);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "--selftest" {
        let ok = check::self_test(&args[2]);
        std::process::exit(if ok { 0 } else { 1 });
    }
    if args.len() >= 3 && args[1] == "--roundtrip" {
        let ok = check::round_trip(&args[2]);
        std::process::exit(if ok { 0 } else { 1 });
    }
    if args.len() >= 3 && args[1] == "--report" {
        check::report(&args[2]);
        return;
    }
    if args.len() >= 3 && args[1] == "--nvprobe" {
        let out = match nvidia::Nv::open() {
            Ok(nv) => [nvidia::POWER_MODE, nvidia::PRERENDER, nvidia::SHADER_CACHE_SIZE, nvidia::TEX_QUALITY].iter().map(|&id| nv.probe(id)).collect::<Vec<_>>().join("\n"),
            Err(e) => format!("open failed: {e}"),
        };
        let _ = std::fs::write(&args[2], out);
        return;
    }
    if args.len() >= 2 && args[1] == "--uninstall" {
        uninstall(args.iter().any(|a| a == "--quiet"));
        return;
    }
    if args.len() >= 3 && args[1] == "--update-check" {
        let log = args[2].clone();
        let lines = std::sync::Mutex::new(String::new());
        update::check_and_download(&|s| lines.lock().map(|mut l| l.push_str(&format!("{s:?}\n"))).unwrap_or(()));
        let _ = std::fs::write(log, lines.into_inner().unwrap_or_default());
        return;
    }
    let shot = arg(&args, "--shot").map(|file| ui::ShotCfg { file, page: page_from(&arg(&args, "--page").unwrap_or_default()), confirm: args.iter().any(|a| a == "--confirm"), demo: args.iter().any(|a| a == "--demo"), frames: 0, sent: false });
    if shot.is_none() {
        std::thread::spawn(update::cleanup_old);
        if update::auto_update() && update::apply_and_restart(&args) {
            return;
        }
    }
    let mut vp = egui::ViewportBuilder::default().with_title("FrameMaster").with_inner_size([1320.0, 880.0]).with_min_inner_size([1080.0, 720.0]);
    if let Some(icon) = logo_icon() {
        vp = vp.with_icon(Arc::new(icon));
    }
    let opts = eframe::NativeOptions { viewport: vp, centered: true, ..Default::default() };
    let updated = args.iter().any(|a| a == "--updated");
    let result = eframe::run_native("FrameMaster", opts, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, shot, updated)))));
    if let Err(e) = result {
        win::message_box(&format!("FrameMaster could not open its window on this PC, so it closed. Nothing was changed.\n\nDetails: {e}"), "FrameMaster", 0x30);
    }
}
