//! The undo journal. Before FrameMaster changes anything it writes down exactly what was there, so every
//! change can be put back: registry values (or that the value didn't exist), service start types, the power
//! plan, the display mode, NVIDIA driver settings, mouse/keyboard settings and startup entries.
//! Stored as plain text in %LocalAppData%\FrameMaster\undo.txt.
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Orig {
    /// Registry value: hive ("HKCU"/"HKLM"/"HKU"), key path, value name, Some((type, bytes)) or None = didn't exist.
    Reg { hive: String, path: String, name: String, value: Option<(u32, Vec<u8>)> },
    /// Service start type (2 automatic, 3 manual, 4 disabled), plus the "delayed start" flag.
    Service { name: String, start: u32, delayed: bool },
    /// Active power plan GUID.
    PowerPlan { guid: String },
    /// One setting inside a power plan (plugged-in value): plan, subgroup and setting GUIDs.
    PowerValue { scheme: String, sub: String, setting: String, value: u32 },
    /// Power mode overlay GUID (laptops: Best power efficiency / Balanced / Best performance).
    PowerMode { guid: String },
    /// Display mode of one monitor.
    Display { device: String, width: u32, height: u32, hz: u32, bits: u32 },
    /// NVIDIA global driver setting: Some(value) or None = it was at the driver's default.
    Nvidia { id: u32, value: Option<u32> },
    /// SystemParametersInfo values (mouse acceleration, sticky keys...): which, and the numbers.
    Spi { which: String, values: Vec<u32> },
    /// One "key=value;" part inside a registry text (DirectX's DirectXUserGlobalSettings holds several
    /// switches in one value): undoing puts back only this part, never the others.
    /// `existed`: whether the registry value existed at all (if not, undo removes it again once it is empty).
    Kv { hive: String, path: String, name: String, key: String, value: Option<String>, existed: bool },
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub tweak: String,
    pub when: String,
    pub orig: Orig,
}

#[derive(Default)]
pub struct Journal {
    pub entries: Vec<Entry>,
    path: String,
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n")
}
fn unesc(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).filter_map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()).collect()
}

impl Orig {
    /// Two records about the same thing (same registry value, same service...) share a key.
    pub fn key(&self) -> String {
        match self {
            Orig::Reg { hive, path, name, .. } => format!("reg|{hive}|{}|{}", path.to_lowercase(), name.to_lowercase()),
            Orig::Service { name, .. } => format!("svc|{}", name.to_lowercase()),
            Orig::PowerPlan { .. } => "powerplan".into(),
            Orig::PowerValue { scheme, setting, .. } => format!("pv|{scheme}|{setting}"),
            Orig::PowerMode { .. } => "powermode".into(),
            Orig::Display { device, .. } => format!("display|{device}"),
            Orig::Nvidia { id, .. } => format!("nv|{id:08x}"),
            Orig::Spi { which, .. } => format!("spi|{which}"),
            Orig::Kv { hive, path, name, key, .. } => format!("kv|{hive}|{}|{}|{}", path.to_lowercase(), name.to_lowercase(), key.to_lowercase()),
        }
    }
    fn encode(&self) -> String {
        match self {
            Orig::Reg { hive, path, name, value } => match value {
                Some((t, b)) => format!("REG\t{}\t{}\t{}\t{}\t{}", esc(hive), esc(path), esc(name), t, hex(b)),
                None => format!("REG\t{}\t{}\t{}\tABSENT\t", esc(hive), esc(path), esc(name)),
            },
            Orig::Service { name, start, delayed } => format!("SVC\t{}\t{}\t{}", esc(name), start, *delayed as u8),
            Orig::PowerPlan { guid } => format!("PLAN\t{guid}"),
            Orig::PowerValue { scheme, sub, setting, value } => format!("PVAL\t{scheme}\t{sub}\t{setting}\t{value}"),
            Orig::PowerMode { guid } => format!("MODE\t{guid}"),
            Orig::Display { device, width, height, hz, bits } => format!("DISP\t{}\t{width}\t{height}\t{hz}\t{bits}", esc(device)),
            Orig::Nvidia { id, value } => format!("NV\t{id}\t{}", value.map_or("DEFAULT".to_string(), |v| v.to_string())),
            Orig::Spi { which, values } => format!("SPI\t{}\t{}", esc(which), values.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",")),
            Orig::Kv { hive, path, name, key, value, existed } => format!("KV\t{}\t{}\t{}\t{}\t{}\t{}", esc(hive), esc(path), esc(name), esc(key), value.as_ref().map_or("\u{1}".to_string(), |v| esc(v)), *existed as u8),
        }
    }
    fn decode(f: &[&str]) -> Option<Orig> {
        Some(match *f.first()? {
            "REG" => Orig::Reg {
                hive: unesc(f.get(1)?),
                path: unesc(f.get(2)?),
                name: unesc(f.get(3)?),
                value: if *f.get(4)? == "ABSENT" { None } else { Some((f.get(4)?.parse().ok()?, unhex(f.get(5).unwrap_or(&"")))) },
            },
            "SVC" => Orig::Service { name: unesc(f.get(1)?), start: f.get(2)?.parse().ok()?, delayed: *f.get(3)? == "1" },
            "PLAN" => Orig::PowerPlan { guid: f.get(1)?.to_string() },
            "PVAL" => Orig::PowerValue { scheme: f.get(1)?.to_string(), sub: f.get(2)?.to_string(), setting: f.get(3)?.to_string(), value: f.get(4)?.parse().ok()? },
            "MODE" => Orig::PowerMode { guid: f.get(1)?.to_string() },
            "DISP" => Orig::Display { device: unesc(f.get(1)?), width: f.get(2)?.parse().ok()?, height: f.get(3)?.parse().ok()?, hz: f.get(4)?.parse().ok()?, bits: f.get(5)?.parse().ok()? },
            "NV" => Orig::Nvidia { id: f.get(1)?.parse().ok()?, value: if *f.get(2)? == "DEFAULT" { None } else { Some(f.get(2)?.parse().ok()?) } },
            "KV" => Orig::Kv {
                hive: unesc(f.get(1)?),
                path: unesc(f.get(2)?),
                name: unesc(f.get(3)?),
                key: unesc(f.get(4)?),
                value: if *f.get(5)? == "\u{1}" { None } else { Some(unesc(f.get(5)?)) },
                existed: f.get(6).map_or(true, |x| *x == "1"),
            },
            "SPI" => Orig::Spi { which: unesc(f.get(1)?), values: f.get(2)?.split(',').filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect() },
            _ => return None,
        })
    }
}

pub fn data_dir() -> String {
    format!("{}\\FrameMaster", std::env::var("LOCALAPPDATA").unwrap_or_default())
}

fn now_text() -> String {
    // seconds since 1970, shown as a local date by the window
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs().to_string()).unwrap_or_default()
}

impl Journal {
    pub fn load() -> Journal {
        Journal::load_from(&format!("{}\\undo.txt", data_dir()))
    }
    pub fn load_from(path: &str) -> Journal {
        let mut j = Journal { entries: Vec::new(), path: path.to_string() };
        if let Ok(txt) = std::fs::read_to_string(path) {
            for line in txt.lines() {
                let f: Vec<&str> = line.split('\t').collect();
                if f.len() < 3 {
                    continue;
                }
                if let Some(orig) = Orig::decode(&f[2..]) {
                    j.entries.push(Entry { tweak: unesc(f[0]), when: f[1].to_string(), orig });
                }
            }
        }
        j
    }
    fn save(&self) -> Result<(), String> {
        if let Some(dir) = std::path::Path::new(&self.path).parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let body: String = self.entries.iter().map(|e| format!("{}\t{}\t{}\n", esc(&e.tweak), e.when, e.orig.encode())).collect();
        let tmp = format!("{}.tmp", self.path);
        std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }
    /// Remember the original before a change. Only the FIRST original per change is kept: applying twice
    /// never loses it. Written to disk before the change is made.
    pub fn remember(&mut self, tweak: &str, orig: Orig) -> Result<(), String> {
        let key = orig.key();
        if self.entries.iter().any(|e| e.tweak == tweak && e.orig.key() == key) {
            return Ok(());
        }
        self.entries.push(Entry { tweak: tweak.to_string(), when: now_text(), orig });
        self.save()
    }
    pub fn has(&self, tweak: &str) -> bool {
        self.entries.iter().any(|e| e.tweak == tweak)
    }
    pub fn of(&self, tweak: &str) -> Vec<Entry> {
        self.entries.iter().filter(|e| e.tweak == tweak).cloned().collect()
    }
    /// Forget the records of one tweak after it was undone.
    pub fn forget(&mut self, tweak: &str, keys: &[String]) -> Result<(), String> {
        self.entries.retain(|e| !(e.tweak == tweak && keys.contains(&e.orig.key())));
        self.save()
    }
    pub fn tweaks(&self) -> Vec<String> {
        let mut seen: HashMap<String, ()> = HashMap::new();
        let mut v = Vec::new();
        for e in &self.entries {
            if seen.insert(e.tweak.clone(), ()).is_none() {
                v.push(e.tweak.clone());
            }
        }
        v
    }
}
