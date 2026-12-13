//! Finds installed games (Steam, Epic and the Xbox app) and their program files, so laptops with two graphics chips
//! can be told to run every game on the fast one.
use crate::win::{self, join};
use regex_lite::Regex;
use winreg::enums::*;
use winreg::RegKey;

pub struct Game {
    pub name: String,
    pub store: &'static str,
    pub exes: Vec<String>,
}

/// Program files in a game folder that are the game itself (not installers, crash reporters or redistributables).
fn game_exes(dir: &str) -> Vec<String> {
    const SKIP: &[&str] = &[
        "unins", "setup", "install", "redist", "vcredist", "vc_redist", "dxsetup", "crash", "report", "helper", "update", "patcher", "dotnet", "directx", "physx", "oalinst",
        "ue4prereq", "ueprereq", "easyanticheat_setup", "cleanup", "touchup", "quicksfv", "7z", "python", "cefprocess", "webhelper", "unitycrash",
    ];
    let mut found: Vec<(i64, String)> = Vec::new();
    let mut stack = vec![(dir.to_string(), 0u32)];
    while let Some((d, depth)) = stack.pop() {
        let mut l = Vec::new();
        if !win::list(&d, &mut l) {
            continue;
        }
        for e in &l {
            if e.is_reparse() {
                continue;
            }
            let low = e.name.to_lowercase();
            if e.is_dir() {
                let skip_dir = ["redist", "_commonredist", "directx", "vcredist", "support", "installers", "__installer", "engine\\extras"].iter().any(|s| low == *s);
                if depth < 4 && !skip_dir {
                    stack.push((join(&d, &e.name), depth + 1));
                }
                continue;
            }
            if low.ends_with(".exe") && e.size > 200 * 1024 && !SKIP.iter().any(|s| low.contains(s)) {
                found.push((e.size, join(&d, &e.name)));
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().take(6).map(|(_, p)| p).collect()
}

pub fn find() -> Vec<Game> {
    let mut out: Vec<Game> = Vec::new();
    // Steam: libraries from libraryfolders.vdf, games from appmanifest_*.acf
    if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey("Software\\Valve\\Steam") {
        let steam: String = k.get_value("SteamPath").unwrap_or_default();
        if !steam.is_empty() {
            let steam = steam.replace('/', "\\");
            let mut libs = vec![steam.clone()];
            if let Ok(txt) = std::fs::read_to_string(format!("{steam}\\steamapps\\libraryfolders.vdf")) {
                let re = Regex::new(r#""path"\s+"([^"]+)""#).expect("re");
                for c in re.captures_iter(&txt) {
                    let p = c[1].replace("\\\\", "\\");
                    if !libs.iter().any(|l| win::eq_ic(l, &p)) {
                        libs.push(p);
                    }
                }
            }
            let name_re = Regex::new(r#""name"\s+"([^"]+)""#).expect("re");
            let dir_re = Regex::new(r#""installdir"\s+"([^"]+)""#).expect("re");
            for lib in libs {
                let sa = join(&lib, "steamapps");
                let mut l = Vec::new();
                if !win::list(&sa, &mut l) {
                    continue;
                }
                for e in l.iter().filter(|e| e.name.to_lowercase().starts_with("appmanifest_")) {
                    let Ok(txt) = std::fs::read_to_string(join(&sa, &e.name)) else { continue };
                    let (Some(n), Some(d)) = (name_re.captures(&txt), dir_re.captures(&txt)) else { continue };
                    let name = n[1].to_string();
                    let low = name.to_lowercase();
                    if low.contains("redistributable") || low.contains("proton") || low.contains("steamworks") || low.contains("steam linux runtime") {
                        continue;
                    }
                    let dir = format!("{sa}\\common\\{}", d[1].replace("\\\\", "\\"));
                    let exes = game_exes(&dir);
                    if !exes.is_empty() {
                        out.push(Game { name, store: "Steam", exes });
                    }
                }
            }
        }
    }
    // Epic: one .item manifest per game
    let pd = std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into());
    let man = format!("{pd}\\Epic\\EpicGamesLauncher\\Data\\Manifests");
    let mut l = Vec::new();
    if win::list(&man, &mut l) {
        let name_re = Regex::new(r#""DisplayName"\s*:\s*"([^"]+)""#).expect("re");
        let loc_re = Regex::new(r#""InstallLocation"\s*:\s*"([^"]+)""#).expect("re");
        for e in l.iter().filter(|e| e.name.to_lowercase().ends_with(".item")) {
            let Ok(txt) = std::fs::read_to_string(join(&man, &e.name)) else { continue };
            let (Some(n), Some(loc)) = (name_re.captures(&txt), loc_re.captures(&txt)) else { continue };
            let dir = loc[1].replace("\\\\", "\\").replace('/', "\\");
            let exes = game_exes(&dir);
            if !exes.is_empty() {
                out.push(Game { name: n[1].to_string(), store: "Epic", exes });
            }
        }
    }
    // Xbox app / Game Pass: <drive>\\XboxGames\\<game>\\Content
    for root in win::fixed_drives() {
        let xg = join(&root, "XboxGames");
        let mut l = Vec::new();
        if !win::list(&xg, &mut l) {
            continue;
        }
        for e in l.iter().filter(|e| e.is_dir() && !e.is_reparse() && !e.name.starts_with('.') && !e.name.eq_ignore_ascii_case("GameSave")) {
            let content = format!("{xg}\\{}\\Content", e.name);
            let exes = game_exes(&content);
            if !exes.is_empty() {
                out.push(Game { name: e.name.clone(), store: "Xbox", exes });
            }
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}
