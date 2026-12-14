# FrameMaster

**A safe Windows gaming tune-up.** FrameMaster switches on the Windows, power and graphics settings that actually help games, explains each one (what it does, what you gain, and the catch), and can undo every change it makes.

![Overview](docs/screenshots/overview.png)

## The Master family

All free and open source, all made the same careful way. **[MasterSuite](https://github.com/OrionVW42/MasterSuite)** has every tool in one app, a tab each.

| App | What it does |
|---|---|
| [MasterSuite](https://github.com/OrionVW42/MasterSuite) | All of the tools below in one app, a tab each. Each tool only runs when you start it. |
| [SpaceMaster](https://github.com/OrionVW42/SpaceMaster) | Safe disk space cleaner |
| **FrameMaster** (this one) | Safe gaming tune-up |
| [UpdateMaster](https://github.com/OrionVW42/UpdateMaster) | Keeps your whole PC up to date and healthy |

## Download

Get the latest version from **[Releases](https://github.com/OrionVW42/FrameMaster/releases/latest)**:

| File | What it is |
|---|---|
| `FrameMaster.exe` | **Standalone.** Double-click and go, nothing gets installed. |
| `FrameMasterSetup.exe` | **Installer.** Installs for your Windows account only (no admin prompt), adds Start menu and Desktop shortcuts, and can be removed from Settings > Apps. The installer opens the app only when you press Finish. Silent install: `FrameMasterSetup.exe /S` |

Works on any Windows 10 or 11 PC with nothing else installed. FrameMaster **updates itself** from this repository's Releases (each download is checked against its published SHA-256 fingerprint).

> The exe isn't code-signed yet, so Windows SmartScreen may warn the first time: **More info → Run anyway**.

## How it works

1. Open it. FrameMaster reads your PC (graphics, screens, power plan, Windows settings). Nothing is changed.
2. Press **Apply recommended**. You see the full list first and can untick anything.
3. Some changes need administrator rights: use **Restart as administrator** for those.
4. Restart Windows when it says so (GPU scheduling and a couple of others need it).

**Everything can be undone.** Before changing anything, FrameMaster saves the exact original setting. **Changes & undo** lists every change with its own Undo button and "Undo everything". As administrator it also makes a Windows restore point before the first change.

![Graphics](docs/screenshots/graphics.png)

## What it can change

**Recommended** (part of "Apply recommended"):
- Game Mode on, Xbox Game Bar background recording off
- Hardware-accelerated GPU scheduling on, optimizations for windowed games on
- Sticky Keys pop-up off, mouse acceleration off
- Power mode: Best performance
- USB devices never fall asleep while plugged in (no controller or mouse drop-outs after sitting idle)
- Wi-Fi at full speed while plugged in (steadier ping)
- Every screen at its highest refresh rate (your resolution is kept)
- Games use the fast graphics chip (PCs with two graphics chips, like gaming laptops): Steam, Epic and Xbox app games are found automatically
- NVIDIA: prefer maximum performance, low latency mode (through NVIDIA's own NVAPI driver settings)
- Stop Windows uploading updates to other PCs

**Optional** (each one says what it costs): variable refresh rate for all games, transparency off, window animations off, high-performance power plan, PCI Express power saving off, Microsoft Edge not running when closed, power throttling off, NVIDIA unlimited shader cache, NVIDIA texture filtering for performance, Store apps in the background, telemetry service, SysMain, search indexing, network throttling.

**Repairs** (health checks): makes sure the page file and SSD TRIM are on. Some old "tweak" tools switch these off, which causes crashes and slow loading. On a healthy PC they already say On.

**Advanced** (asks again and shows the catch in red): memory integrity off. It can help on some PCs but lowers security, and some anti-cheat systems need it on.

**Startup apps:** switch off apps that start with Windows, the same way Task Manager does. Entries that belong to Windows or a device driver are left alone.

**AMD graphics:** AMD doesn't let other programs change its driver settings safely, so FrameMaster explains what to switch on in AMD Software (Anti-Lag, Boost) and opens it for you.

![Windows](docs/screenshots/windows.png)
![Startup apps](docs/screenshots/startup.png)
![Repairs](docs/screenshots/repair.png)

## What it never does

- Switch off Windows Defender, the firewall or Windows Update
- Delete system apps, drivers or files, or overclock anything
- Apply "tweaks" that measurably do nothing or make things worse (old network registry hacks, timer tricks)
- Change anything without showing what it does and what the catch is
- Send anything about your PC anywhere (the only thing it contacts is GitHub, for updates)

![Advanced](docs/screenshots/advanced.png)

## Build from source

Needs only the Rust toolchain ([rustup](https://rustup.rs)); no Visual Studio:

```
rustup target add x86_64-pc-windows-gnullvm
cargo ship
```

`cargo ship` builds `dist\FrameMaster.exe`, `dist\FrameMasterSetup.exe` and `dist\framemaster-update.json`, and refuses to finish if the builder's user name or home folder ended up inside the exe files.

Test modes of `FrameMaster.exe`:

- `--selftest <log>`: checks the undo journal and registry undo on its own test key, and reads (never changes) the real settings.
- `--roundtrip <log>`: applies and immediately undoes the changes that don't need administrator, checking every original value is back exactly.
- `--report <file>`: read-only report of the PC and every change's state.

## License

MIT
