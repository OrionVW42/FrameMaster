//! The FrameMaster window: overview, one page per kind of change, startup apps, the change history (undo),
//! and settings. Same look as SpaceMaster, in pink and violet.
use crate::journal::Journal;
use crate::startup::{self, StartupApp};
use crate::theme::*;
use crate::tweaks::{self, Cat, Ctx, Level, State, Tweak};
use crate::update;
use crate::win;
use eframe::egui::{self, Align2, Color32, CursorIcon, Pos2, Rect, Rounding, Sense, Stroke, Ui, Vec2};
use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Overview,
    Cat(Cat),
    Startup,
    Changes,
    Settings,
}

fn cat_info(c: Cat) -> (&'static str, &'static str, &'static str) {
    match c {
        Cat::Windows => ("Windows", "\u{E770}", "Windows' own gaming switches: Game Mode, background recording, GPU scheduling, windowed games, keyboard pop-ups and mouse acceleration."),
        Cat::Power => ("Power", "\u{E945}", "How hard the processor is allowed to work. Best performance keeps it boosting instead of saving power."),
        Cat::Graphics => ("Graphics", "\u{E7F4}", "Refresh rate of every screen, which graphics chip games use, and NVIDIA driver settings for frame rate and latency."),
        Cat::Background => ("Background", "\u{E9F5}", "Things Windows does in the background while you play. Only changes with a real effect are listed, and the small ones say so."),
        Cat::Repair => ("Repairs", "\u{E90F}", "Health checks for settings that hurt games, often left behind by other \"tweak\" tools. On a healthy PC everything here already says On."),
        Cat::Advanced => ("Advanced", "\u{E7BA}", "Changes with a real trade-off, such as lower security. They are never part of \"Apply recommended\": read the catch first."),
    }
}

pub struct ShotCfg {
    pub file: String,
    pub page: Page,
    pub confirm: bool,
    /// Screenshots for the public README: made-up startup apps instead of this PC's (their paths name the user).
    pub demo: bool,
    pub frames: u32,
    pub sent: bool,
}

/// Background work results.
enum Msg {
    Loaded(Arc<Ctx>, HashMap<&'static str, State>, Vec<StartupApp>),
    Done(Vec<(String, Result<String, String>)>),
}

struct Confirm {
    picks: Vec<&'static str>,
    on: HashSet<&'static str>,
}

pub struct App {
    page: Page,
    ctx: Option<Arc<Ctx>>,
    states: HashMap<&'static str, State>,
    apps: Vec<StartupApp>,
    loading: bool,
    busy: bool,
    journal: Arc<Mutex<Journal>>,
    tweaks: Vec<Tweak>,
    rx: mpsc::Receiver<Msg>,
    tx: mpsc::Sender<Msg>,
    confirm: Option<Confirm>,
    results: Option<Vec<(String, Result<String, String>)>>,
    restart_for: Vec<&'static str>,
    restore_done: bool,
    admin: bool,
    flash: Option<(String, f64)>,
    shot: Option<ShotCfg>,
    frames: u32,
    up: Arc<Mutex<update::Status>>,
    auto_update: bool,
    /// Running inside MasterSuite: the suite does updates and admin restarts.
    embedded: bool,
    ask: Option<SuiteAsk>,
}

enum A {
    Nav(Page),
    Apply(Vec<&'static str>),
    Undo(String),
    UndoAll,
    Recommend,
    /// Advanced changes: show them on the confirmation page first.
    ConfirmOne(&'static str),
    ConfirmToggle(&'static str),
    ConfirmGo,
    CloseConfirm,
    CloseResults,
    StartupSet(usize, bool),
    Admin,
    Refresh,
    CheckUpdate,
    RestartUpdate,
    SetAuto(bool),
    OpenUrl(String),
}

fn bgr(c: Color32) -> u32 {
    (c.b() as u32) << 16 | (c.g() as u32) << 8 | c.r() as u32
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, shot: Option<ShotCfg>, updated: bool) -> App {
        Self::build(&cc.egui_ctx, shot, updated, false)
    }
    /// FrameMaster inside MasterSuite's tab: no self-update (the suite updates itself), admin restarts go through the suite.
    pub fn new_embedded(ctx: &egui::Context) -> App {
        Self::build(ctx, None, false, true)
    }
    fn build(ctx: &egui::Context, shot: Option<ShotCfg>, updated: bool, embedded: bool) -> App {
        install_fonts(ctx);
        apply_style(ctx);
        let (tx, rx) = mpsc::channel();
        let mut a = App {
            page: Page::Overview,
            ctx: None,
            states: HashMap::new(),
            apps: Vec::new(),
            loading: false,
            busy: false,
            journal: Arc::new(Mutex::new(Journal::load())),
            tweaks: tweaks::all(),
            rx,
            tx,
            confirm: None,
            results: None,
            restart_for: Vec::new(),
            restore_done: false,
            admin: win::is_admin(),
            flash: None,
            shot,
            frames: 0,
            up: Arc::new(Mutex::new(update::Status::Idle)),
            auto_update: update::auto_update(),
            embedded,
            ask: None,
        };
        a.refresh();
        if a.shot.is_none() && a.auto_update && !a.embedded {
            a.check_update();
        }
        if updated {
            a.flash = Some((format!("Updated to FrameMaster {}", update::VERSION), 0.0));
        }
        a
    }

    fn refresh(&mut self) {
        if self.loading {
            return;
        }
        self.loading = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let ctx = Arc::new(Ctx::gather());
            let states: HashMap<&'static str, State> = tweaks::states(&ctx).into_iter().collect();
            let apps = startup::list();
            let _ = tx.send(Msg::Loaded(ctx, states, apps));
        });
    }

    fn check_update(&self) {
        let up = self.up.clone();
        std::thread::spawn(move || update::check_and_download(&|s| *up.lock().unwrap_or_else(|e| e.into_inner()) = s));
    }
    fn up_status(&self) -> update::Status {
        self.up.lock().map(|s| s.clone()).unwrap_or(update::Status::Idle)
    }

    fn tweak(&self, id: &str) -> Option<&Tweak> {
        self.tweaks.iter().find(|t| t.id == id)
    }
    fn state(&self, id: &str) -> State {
        let st = self.states.get(id).cloned().unwrap_or(State::NotHere("checking…".into()));
        // can't be read from this account, but FrameMaster made the change itself: it is on
        if matches!(st, State::Unknown(_)) && self.journal.lock().map(|j| j.has(id)).unwrap_or(false) {
            return State::On;
        }
        st
    }
    /// Recommended changes this PC can still use.
    fn open_recommended(&self) -> Vec<&'static str> {
        self.tweaks
            .iter()
            .filter(|t| t.level == Level::Recommended && matches!(self.state(t.id), State::Off | State::Partial(_) | State::Unknown(_)))
            .map(|t| t.id)
            .collect()
    }

    /// Apply changes on a background thread (a restore point first, once per session, when allowed).
    fn run_apply(&mut self, ids: Vec<&'static str>) {
        let Some(ctx) = self.ctx.clone() else { return };
        if ids.is_empty() || self.busy {
            return;
        }
        self.busy = true;
        for id in &ids {
            if self.tweak(id).map_or(false, |t| t.restart) && !self.restart_for.contains(id) {
                self.restart_for.push(id);
            }
        }
        let tx = self.tx.clone();
        let journal = self.journal.clone();
        let want_restore = !self.restore_done && self.admin;
        self.restore_done = true;
        std::thread::spawn(move || {
            let all = tweaks::all();
            let mut out = Vec::new();
            if want_restore {
                match crate::sys::restore_point("Before FrameMaster changes") {
                    Ok(()) => out.push(("Windows restore point".to_string(), Ok("made, so Windows can roll back everything if ever needed".to_string()))),
                    Err(e) => out.push(("Windows restore point".to_string(), Err(e))),
                }
            }
            let mut j = journal.lock().unwrap_or_else(|e| e.into_inner());
            for id in ids {
                let Some(t) = all.iter().find(|t| t.id == id) else { continue };
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (t.apply)(&ctx, &mut j))).unwrap_or_else(|_| Err("stopped by an unexpected problem; nothing else was changed".into()));
                out.push((t.title.to_string(), r));
            }
            drop(j);
            let _ = tx.send(Msg::Done(out));
        });
    }

    fn run_undo(&mut self, ids: Vec<String>) {
        if self.busy || ids.is_empty() {
            return;
        }
        self.busy = true;
        let tx = self.tx.clone();
        let journal = self.journal.clone();
        let titles: HashMap<String, String> = ids.iter().map(|id| (id.clone(), self.title_of(id))).collect();
        std::thread::spawn(move || {
            let mut j = journal.lock().unwrap_or_else(|e| e.into_inner());
            let mut out = Vec::new();
            for id in ids {
                let r = tweaks::undo(&id, &mut j);
                out.push((format!("Undo: {}", titles.get(&id).cloned().unwrap_or(id.clone())), r));
            }
            drop(j);
            let _ = tx.send(Msg::Done(out));
        });
    }

    fn title_of(&self, id: &str) -> String {
        if let Some(t) = self.tweak(id) {
            return t.title.to_string();
        }
        if let Some(rest) = id.strip_prefix("startup:") {
            return format!("Startup app: {}", rest.splitn(3, ':').nth(2).unwrap_or(rest));
        }
        id.to_string()
    }

    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Loaded(c, st, apps) => {
                    self.ctx = Some(c);
                    self.states = st;
                    self.apps = if self.shot.as_ref().map_or(false, |s| s.demo) { demo_apps() } else { apps };
                    self.loading = false;
                    self.admin = win::is_admin();
                }
                Msg::Done(res) => {
                    self.busy = false;
                    self.results = Some(res);
                    self.confirm = None;
                    self.refresh();
                }
            }
        }
        if self.loading || self.busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn act(&mut self, acts: Vec<A>) {
        for a in acts {
            match a {
                A::Nav(p) => {
                    self.page = p;
                    self.results = None;
                }
                A::Apply(ids) => self.run_apply(ids),
                A::Undo(id) => self.run_undo(vec![id]),
                A::UndoAll => {
                    let ids = self.journal.lock().map(|j| j.tweaks()).unwrap_or_default();
                    self.run_undo(ids);
                }
                A::Recommend => {
                    let picks = self.open_recommended();
                    let on: HashSet<&'static str> = picks.iter().copied().filter(|id| self.admin || !self.tweak(id).map_or(false, |t| t.admin)).collect();
                    self.confirm = Some(Confirm { picks, on });
                }
                A::ConfirmOne(id) => {
                    self.confirm = Some(Confirm { picks: vec![id], on: HashSet::new() });
                }
                A::ConfirmToggle(id) => {
                    if let Some(c) = &mut self.confirm {
                        if !c.on.remove(id) {
                            c.on.insert(id);
                        }
                    }
                }
                A::ConfirmGo => {
                    if let Some(c) = self.confirm.take() {
                        let ids: Vec<&'static str> = c.picks.into_iter().filter(|id| c.on.contains(id)).collect();
                        self.run_apply(ids);
                    }
                }
                A::CloseConfirm => self.confirm = None,
                A::CloseResults => self.results = None,
                A::StartupSet(i, on) => {
                    if let Some(app) = self.apps.get(i).cloned() {
                        let id = startup::tweak_id(&app);
                        let has = self.journal.lock().map(|j| j.has(&id)).unwrap_or(false);
                        if on && has {
                            self.run_undo(vec![id]);
                        } else {
                            let r = {
                                let mut j = self.journal.lock().unwrap_or_else(|e| e.into_inner());
                                startup::set(&mut j, &app, on)
                            };
                            match r {
                                Ok(()) => self.flash = Some((format!("{} will {} with Windows", app.name, if on { "start" } else { "no longer start" }), 0.0)),
                                Err(e) => self.flash = Some((format!("{}: {}", app.name, e), 0.0)),
                            }
                            self.refresh();
                        }
                    }
                }
                A::Admin => {
                    if self.embedded {
                        self.ask = Some(SuiteAsk::RestartAsAdmin);
                    } else if let Ok(exe) = std::env::current_exe() {
                        if win::shell_open("runas", &exe.to_string_lossy(), "") {
                            std::process::exit(0);
                        }
                    }
                }
                A::Refresh => self.refresh(),
                A::CheckUpdate => self.check_update(),
                A::RestartUpdate => {
                    let args: Vec<String> = std::env::args().collect();
                    if !self.busy && update::apply_and_restart(&args) {
                        std::process::exit(0);
                    }
                }
                A::SetAuto(on) => {
                    self.auto_update = on;
                    update::set_auto_update(on);
                }
                A::OpenUrl(u) => {
                    win::shell_open("open", &u, "");
                }
            }
        }
    }
}

// ---------- widgets ----------
#[derive(Clone, Copy, PartialEq)]
enum B {
    Primary,
    Ghost,
    Chip(bool),
    Danger,
}

fn button(ui: &mut Ui, label: &str, icon: Option<&str>, kind: B, enabled: bool) -> egui::Response {
    let font = if matches!(kind, B::Chip(_)) { fsb(12.5) } else { fsb(14.0) };
    let h = if matches!(kind, B::Chip(_)) { 30.0 } else { 40.0 };
    let iw = if icon.is_some() { 22.0 } else { 0.0 };
    let pad = if matches!(kind, B::Chip(_)) { 26.0 } else { 36.0 };
    let w = text_w(ui, label, font.clone()) + iw + pad;
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, h), if enabled { Sense::click() } else { Sense::hover() });
    let hov = enabled && resp.hovered();
    let p = ui.painter();
    let rr = Rounding::same(h / 2.0);
    let (bg, fg, stroke) = match kind {
        B::Primary => {
            if enabled {
                p.rect_filled(r.expand(if hov { 5.0 } else { 3.0 }), Rounding::same(h / 2.0 + 4.0), alpha(ACCENT, if hov { 0.22 } else { 0.12 }));
            }
            (if enabled { if hov { mix(ACCENT, Color32::WHITE, 0.15) } else { ACCENT } } else { alpha(ACCENT, 0.25) }, if enabled { ON_ACCENT } else { alpha(ON_ACCENT, 0.7) }, Stroke::NONE)
        }
        B::Danger => (if hov { mix(DANGER, Color32::WHITE, 0.12) } else { DANGER }, Color32::from_rgb(40, 6, 6), Stroke::NONE),
        B::Ghost => (if hov { CARD_HI } else { CARD }, if enabled { TEXT } else { DIM }, Stroke::new(1.0, if hov { alpha(ACCENT, 0.6) } else { LINE })),
        B::Chip(on) => {
            if on {
                (alpha(ACCENT, 0.16), ACCENT, Stroke::new(1.0, alpha(ACCENT, 0.55)))
            } else {
                (if hov { CARD_HI } else { Color32::TRANSPARENT }, if hov { TEXT } else { SUB }, Stroke::new(1.0, if hov { LINE } else { alpha(LINE, 0.7) }))
            }
        }
    };
    p.rect_filled(r, rr, bg);
    if stroke.width > 0.0 {
        p.rect_stroke(r, rr, stroke);
    }
    let mut x = r.left() + pad / 2.0;
    if let Some(ic) = icon {
        p.text(Pos2::new(x + 8.0, r.center().y + 1.0), Align2::CENTER_CENTER, ic, ficon(if matches!(kind, B::Chip(_)) { 12.0 } else { 14.0 }), fg);
        x += iw;
    }
    p.text(Pos2::new(x, r.center().y), Align2::LEFT_CENTER, label, font, fg);
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// A button drawn at a fixed spot, right edge at `right` (placing a normal widget would move the layout cursor).
/// Returns the clicked flag and the button's rectangle.
fn button_at(ui: &mut Ui, right: Pos2, id: egui::Id, label: &str, icon: Option<&str>, kind: B, enabled: bool) -> (bool, Rect) {
    let font = fsb(14.0);
    let h = 40.0;
    let iw = if icon.is_some() { 22.0 } else { 0.0 };
    let w = text_w(ui, label, font.clone()) + iw + 36.0;
    let r = Rect::from_min_size(Pos2::new(right.x - w, right.y - h / 2.0), Vec2::new(w, h));
    let resp = ui.interact(r, id, if enabled { Sense::click() } else { Sense::hover() });
    let hov = enabled && resp.hovered();
    let p = ui.painter();
    let rr = Rounding::same(h / 2.0);
    let (bg, fg, stroke) = match kind {
        B::Primary | B::Chip(_) => {
            if enabled {
                p.rect_filled(r.expand(if hov { 5.0 } else { 3.0 }), Rounding::same(h / 2.0 + 4.0), alpha(ACCENT, if hov { 0.22 } else { 0.12 }));
            }
            (if enabled { if hov { mix(ACCENT, Color32::WHITE, 0.15) } else { ACCENT } } else { alpha(ACCENT, 0.25) }, if enabled { ON_ACCENT } else { alpha(ON_ACCENT, 0.7) }, Stroke::NONE)
        }
        B::Danger => (if hov { mix(DANGER, Color32::WHITE, 0.12) } else { DANGER }, Color32::from_rgb(40, 6, 6), Stroke::NONE),
        B::Ghost => (if hov { CARD_HI } else { CARD }, if enabled { TEXT } else { DIM }, Stroke::new(1.0, if hov { alpha(ACCENT, 0.6) } else { LINE })),
    };
    p.rect_filled(r, rr, bg);
    if stroke.width > 0.0 {
        p.rect_stroke(r, rr, stroke);
    }
    let mut x = r.left() + 18.0;
    if let Some(ic) = icon {
        p.text(Pos2::new(x + 8.0, r.center().y + 1.0), Align2::CENTER_CENTER, ic, ficon(14.0), fg);
        x += iw;
    }
    p.text(Pos2::new(x, r.center().y), Align2::LEFT_CENTER, label, font, fg);
    let clicked = enabled && resp.on_hover_cursor(CursorIcon::PointingHand).clicked();
    (clicked, r)
}

fn card(ui: &mut Ui, fill: Color32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::none().fill(fill).rounding(Rounding::same(16.0)).stroke(Stroke::new(1.0, LINE)).inner_margin(egui::Margin::same(20.0)).show(ui, add);
}

fn icon_label(ui: &mut Ui, icon: &str, col: Color32, text: egui::RichText) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(egui::RichText::new(icon).font(ficon(13.0)).color(col));
        ui.label(text);
    });
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", n, if n == 1 { one } else { many })
}

fn level_name(l: Level) -> &'static str {
    match l {
        Level::Recommended => "RECOMMENDED",
        Level::Optional => "OPTIONAL",
        Level::Advanced => "ADVANCED",
    }
}

// ---------- frame ----------
impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frames += 1;
        if self.frames == 2 || self.frames == 30 {
            win::style_own_window(bgr(PANEL), bgr(TEXT));
        }
        self.poll(ctx);
        if ctx.input(|i| i.viewport().close_requested()) && self.busy {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose); // never stop half way through changes
            self.flash = Some(("Please wait: FrameMaster is finishing the changes.".into(), 0.0));
        }
        let mut acts: Vec<A> = Vec::new();
        egui::SidePanel::left("nav").exact_width(258.0).resizable(false).frame(egui::Frame::none().fill(PANEL)).show(ctx, |ui| nav(ui, self, &mut acts));
        egui::CentralPanel::default().frame(egui::Frame::none().fill(BG)).show(ctx, |ui| {
            let full = ui.max_rect();
            dot_grid(ui.painter(), full);
            grad_rect(ui.painter(), Rect::from_min_size(full.min, Vec2::new(full.width(), 2.0)), alpha(ACCENT, 0.7), alpha(ACCENT2, 0.7), true);
            if self.confirm.is_some() {
                confirm_page(ui, self, &mut acts);
            } else if let Some(res) = &self.results {
                results_page(ui, res, &self.restart_for, &mut acts);
            } else {
                match self.page {
                    Page::Overview => overview(ui, self, &mut acts),
                    Page::Cat(c) => cat_page(ui, self, c, &mut acts),
                    Page::Startup => startup_page(ui, self, &mut acts),
                    Page::Changes => changes_page(ui, self, &mut acts),
                    Page::Settings => settings_page(ui, self, &mut acts),
                }
            }
            if let Some((msg, t)) = &mut self.flash {
                let now = ui.input(|i| i.time);
                if *t == 0.0 {
                    *t = now.max(0.001);
                }
                if now - *t < 3.5 {
                    let r = Rect::from_center_size(Pos2::new(full.center().x, full.bottom() - 40.0), Vec2::new(text_w(ui, msg, fsb(14.0)) + 40.0, 40.0));
                    ui.painter().rect_filled(r, Rounding::same(20.0), CARD_HI);
                    ui.painter().rect_stroke(r, Rounding::same(20.0), Stroke::new(1.0, alpha(ACCENT, 0.6)));
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, msg.as_str(), fsb(14.0), TEXT);
                    ui.ctx().request_repaint();
                }
            }
        });
        self.act(acts);
        self.shot_step(ctx);
    }
}

impl App {
    fn shot_step(&mut self, ctx: &egui::Context) {
        let Some(s) = &mut self.shot else { return };
        if self.ctx.is_none() {
            return;
        }
        if s.frames == 0 {
            self.page = s.page;
            if s.confirm {
                let picks = self.open_recommended();
                let on: HashSet<&'static str> = picks.iter().copied().collect();
                self.confirm = Some(Confirm { picks, on });
            }
        }
        let s = self.shot.as_mut().expect("shot");
        s.frames += 1;
        if s.frames == 12 && !s.sent {
            s.sent = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }
        let file = s.file.clone();
        let mut done = false;
        ctx.input(|i| {
            for e in &i.raw.events {
                if let egui::Event::Screenshot { image, .. } = e {
                    let _ = save_png(&file, image.size[0] as u32, image.size[1] as u32, image.as_raw());
                    done = true;
                }
            }
        });
        if done {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint();
    }
}

fn save_png(path: &str, w: u32, h: u32, rgba: &[u8]) -> Option<()> {
    let f = std::fs::File::create(path).ok()?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().ok()?;
    wr.write_image_data(rgba).ok()?;
    Some(())
}

// ---------- navigation ----------
fn nav(ui: &mut Ui, app: &App, acts: &mut Vec<A>) {
    let full = ui.max_rect();
    let p = ui.painter().clone();
    p.line_segment([full.right_top(), full.right_bottom()], Stroke::new(1.0, LINE));
    let lc = Pos2::new(full.left() + 40.0, full.top() + 44.0);
    glow(&p, lc, 34.0, ACCENT, 1.0);
    ring(&p, lc, 15.0, 3.5, 0.75, ACCENT, alpha(ACCENT2, 0.35));
    p.circle_filled(lc, 4.0, TEXT);
    p.text(Pos2::new(full.left() + 66.0, full.top() + 34.0), Align2::LEFT_CENTER, "FrameMaster", fb(20.0), TEXT);
    p.text(Pos2::new(full.left() + 67.0, full.top() + 56.0), Align2::LEFT_CENTER, format!("GAMING TUNE-UP  ·  {}", update::VERSION), fsb(9.5), alpha(ACCENT, 0.9));

    let count = |c: Cat| -> (usize, usize) {
        let ts: Vec<&Tweak> = app.tweaks.iter().filter(|t| t.cat == c).collect();
        let avail = ts.iter().filter(|t| !matches!(app.state(t.id), State::NotHere(_))).count();
        let on = ts.iter().filter(|t| app.state(t.id) == State::On).count();
        (on, avail)
    };
    let mut entries: Vec<(Page, String, &str, String)> = vec![(Page::Overview, "Overview".into(), "\u{E80F}", if app.loading && app.ctx.is_none() { "Checking your PC…".into() } else { "Summary".into() })];
    for c in tweaks::CATS {
        let (t, i, _) = cat_info(c);
        let (on, avail) = count(c);
        entries.push((Page::Cat(c), t.into(), i, if app.ctx.is_none() { "…".into() } else { format!("{on} of {avail} on") }));
    }
    let off_apps = app.apps.iter().filter(|a| !a.enabled).count();
    entries.push((Page::Startup, "Startup apps".into(), "\u{E7B5}", format!("{} · {} off", plural(app.apps.len(), "app", "apps"), off_apps)));
    let changes = app.journal.lock().map(|j| j.tweaks().len()).unwrap_or(0);
    entries.push((Page::Changes, "Changes & undo".into(), "\u{E81C}", if changes == 0 { "Nothing changed yet".into() } else { plural(changes, "change made", "changes made") }));
    entries.push((
        Page::Settings,
        "Settings".into(),
        "\u{E713}",
        match app.up_status() {
            update::Status::Ready(v) => format!("Update {v} ready"),
            _ => format!("Version {}", update::VERSION),
        },
    ));
    let mut y = full.top() + 96.0;
    for (pg, title, icon, sub) in entries {
        let r = Rect::from_min_size(Pos2::new(full.left() + 12.0, y), Vec2::new(full.width() - 24.0, 52.0));
        let resp = ui.interact(r, ui.id().with(("nav", title.as_str())), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let on = app.page == pg && app.confirm.is_none() && app.results.is_none();
        if on {
            p.rect_filled(r, Rounding::same(12.0), alpha(ACCENT, 0.10));
            p.rect_filled(Rect::from_min_size(Pos2::new(r.left(), r.top() + 14.0), Vec2::new(3.0, 24.0)), Rounding::same(2.0), ACCENT);
        } else if resp.hovered() {
            p.rect_filled(r, Rounding::same(12.0), CARD);
        }
        let col = if on { ACCENT } else { MUTED };
        p.text(Pos2::new(r.left() + 24.0, r.center().y + 1.0), Align2::CENTER_CENTER, icon, ficon(16.0), col);
        p.text(Pos2::new(r.left() + 46.0, r.top() + 17.0), Align2::LEFT_CENTER, &title, fsb(14.0), if on { TEXT } else { SUB });
        p.text(Pos2::new(r.left() + 46.0, r.top() + 36.0), Align2::LEFT_CENTER, &sub, f(11.5), if on { MUTED } else { DIM });
        if resp.clicked() {
            acts.push(A::Nav(pg));
        }
        y += 54.0;
        if matches!(pg, Page::Overview | Page::Cat(Cat::Advanced) | Page::Changes) {
            p.line_segment([Pos2::new(r.left() + 10.0, y + 3.0), Pos2::new(r.right() - 10.0, y + 3.0)], Stroke::new(1.0, alpha(LINE, 0.8)));
            y += 8.0;
        }
    }
    let b = Rect::from_min_size(Pos2::new(full.left() + 12.0, full.bottom() - 70.0), Vec2::new(full.width() - 24.0, 56.0));
    p.rect_filled(b, Rounding::same(12.0), CARD);
    let (dot, txt, sub) = if app.admin { (SAFE, "Administrator mode", "Every change is available") } else { (OPT, "Standard mode", "Some changes need admin") };
    p.circle_filled(Pos2::new(b.left() + 18.0, b.top() + 19.0), 4.0, dot);
    p.text(Pos2::new(b.left() + 30.0, b.top() + 19.0), Align2::LEFT_CENTER, txt, fsb(12.5), TEXT);
    p.text(Pos2::new(b.left() + 30.0, b.top() + 38.0), Align2::LEFT_CENTER, sub, f(11.0), DIM);
    if !app.admin {
        let br = Rect::from_min_size(Pos2::new(b.right() - 40.0, b.top() + 12.0), Vec2::new(32.0, 32.0));
        let resp = ui.interact(br, ui.id().with("admin"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Restart as administrator to unlock every change");
        if resp.hovered() {
            p.rect_filled(br, Rounding::same(8.0), alpha(ACCENT, 0.14));
        }
        p.text(br.center(), Align2::CENTER_CENTER, "\u{EA18}", ficon(14.0), if resp.hovered() { ACCENT } else { MUTED });
        if resp.clicked() {
            acts.push(A::Admin);
        }
    }
}

// ---------- overview ----------
fn overview(ui: &mut Ui, app: &App, acts: &mut Vec<A>) {
    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
        ui.add_space(30.0);
        egui::Frame::none().inner_margin(egui::Margin::symmetric(36.0, 0.0)).show(ui, |ui| {
            hero(ui, app, acts);
            ui.add_space(20.0);
            if let Some(ctx) = &app.ctx {
                pc_card(ui, ctx);
                ui.add_space(20.0);
                tiles(ui, app, acts);
                ui.add_space(20.0);
            }
            card(ui, CARD, |ui| {
                ui.set_width(ui.available_width());
                icon_label(ui, "\u{E83D}", ACCENT, egui::RichText::new("What FrameMaster will never do").font(fsb(15.0)).color(TEXT));
                ui.add_space(6.0);
                for l in [
                    "Switch off Windows Defender, the firewall or Windows Update",
                    "Delete system apps, drivers or files, or overclock anything",
                    "Change anything without showing you what it does and what the catch is",
                    "Make a change it can't undo: every original setting is saved first, and a Windows restore point is made",
                ] {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("\u{E73E}").font(ficon(12.0)).color(SAFE));
                        ui.label(egui::RichText::new(l).font(f(13.5)).color(SUB));
                    });
                }
            });
            ui.add_space(30.0);
        });
    });
}

fn hero(ui: &mut Ui, app: &App, acts: &mut Vec<A>) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 250.0), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(r, Rounding::same(22.0), CARD);
    p.rect_stroke(r, Rounding::same(22.0), Stroke::new(1.0, LINE));
    let rc = Pos2::new(r.right() - 150.0, r.center().y);
    let pc = p.with_clip_rect(r.shrink(1.0));
    glow(&pc, rc, 190.0, ACCENT2, 1.0);
    glow(&pc, Pos2::new(r.left() + 40.0, r.top()), 260.0, ACCENT, 0.45);
    let rec: Vec<&Tweak> = app.tweaks.iter().filter(|t| t.level == Level::Recommended && !matches!(app.state(t.id), State::NotHere(_))).collect();
    let on = rec.iter().filter(|t| app.state(t.id) == State::On).count();
    let open = app.open_recommended();
    let frac = if rec.is_empty() { 0.0 } else { on as f32 / rec.len() as f32 };
    let (kicker, title, sub) = if app.ctx.is_none() {
        ("CHECKING", "Looking at your PC…".to_string(), "Reading your graphics, screens, power and Windows settings. Nothing is changed.".to_string())
    } else if open.is_empty() {
        ("ALL SET", "Your PC is tuned for gaming".to_string(), "Every recommended change is on. The optional ones are on each page, with what they cost.".to_string())
    } else {
        (
            "GAMING READINESS",
            format!("{} of {} recommended changes are on", on, rec.len()),
            format!("{} can be switched on in one click. Each one is explained first, and everything can be undone from Changes & undo.", plural(open.len(), "more change", "more changes")),
        )
    };
    p.text(Pos2::new(r.left() + 36.0, r.top() + 48.0), Align2::LEFT_CENTER, kicker, fsb(11.0), ACCENT);
    p.text(Pos2::new(r.left() + 36.0, r.top() + 86.0), Align2::LEFT_CENTER, &title, fb(32.0), TEXT);
    let mut job = egui::text::LayoutJob::single_section(sub, egui::TextFormat { font_id: f(14.5), color: SUB, ..Default::default() });
    job.wrap.max_width = (r.width() - 380.0).max(300.0);
    let g = ui.fonts(|f| f.layout_job(job));
    p.galley(Pos2::new(r.left() + 36.0, r.top() + 112.0), g, SUB);
    let t = ui.input(|i| i.time);
    if app.ctx.is_none() {
        ring(&p, rc, 78.0, 3.0, 1.0, alpha(LINE, 0.9), Color32::TRANSPARENT);
        spinner_arc(&p, rc, 78.0, 8.0, t, ACCENT);
        ui.ctx().request_repaint();
    } else {
        ring(&p, rc, 78.0, 10.0, frac.max(0.02), if open.is_empty() { SAFE } else { ACCENT }, alpha(LINE, 0.9));
        ring(&p, rc, 60.0, 3.0, 1.0, alpha(ACCENT2, 0.5), Color32::TRANSPARENT);
        p.text(rc + Vec2::new(0.0, -8.0), Align2::CENTER_CENTER, format!("{:.0}%", frac * 100.0), fb(26.0), TEXT);
        p.text(rc + Vec2::new(0.0, 18.0), Align2::CENTER_CENTER, "ready", f(12.0), MUTED);
    }
    let br = Rect::from_min_size(Pos2::new(r.left() + 36.0, r.bottom() - 70.0), Vec2::new(r.width() - 360.0, 44.0));
    ui.allocate_ui_at_rect(br, |ui| {
        ui.horizontal(|ui| {
            if button(ui, &format!("Apply recommended  ·  {}", open.len()), Some("\u{E945}"), B::Primary, !open.is_empty() && !app.busy).clicked() {
                acts.push(A::Recommend);
            }
            let needs_admin = open.iter().any(|id| app.tweak(id).map_or(false, |t| t.admin));
            if !app.admin && needs_admin && button(ui, "Restart as administrator", Some("\u{EA18}"), B::Ghost, true).on_hover_text("Some recommended changes need administrator rights").clicked() {
                acts.push(A::Admin);
            }
            if button(ui, "Check again", Some("\u{E72C}"), B::Ghost, !app.loading).clicked() {
                acts.push(A::Refresh);
            }
        });
    });
}

fn pc_card(ui: &mut Ui, ctx: &Ctx) {
    ui.label(egui::RichText::new("YOUR PC").font(fsb(11.0)).color(MUTED));
    ui.add_space(4.0);
    let w = ui.available_width();
    let gap = 14.0;
    let cw = (w - gap * 3.0) / 4.0;
    let (area, _) = ui.allocate_exact_size(Vec2::new(w, 108.0), Sense::hover());
    let p = ui.painter().clone();
    let plan = crate::sys::active_plan().map(|g| crate::sys::plan_name(&g)).unwrap_or_default();
    let screens = ctx.screens.iter().map(|s| format!("{}x{} at {} Hz", s.current.width, s.current.height, s.current.hz)).collect::<Vec<_>>().join(", ");
    let gpus = ctx.pc.gpus.iter().map(|g| g.name.replace(" Laptop GPU", "").replace(" Graphics", "")).collect::<Vec<_>>().join(" + ");
    let cells = [
        ("\u{E950}", "Processor", ctx.pc.cpu.replace(" w/ Radeon 780M Graphics", "").replace("(R)", "").replace("(TM)", ""), format!("{:.0} GB memory", ctx.pc.ram_gb)),
        ("\u{E7F4}", "Graphics", gpus, if ctx.hybrid { "two graphics chips".to_string() } else { "one graphics chip".to_string() }),
        ("\u{E7F8}", "Screen", screens, format!("{}", plural(ctx.screens.len(), "screen", "screens"))),
        ("\u{E7FC}", "Games found", format!("{}", ctx.games.len()), format!("power plan: {plan}")),
    ];
    for (k, (icon, label, value, sub)) in cells.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(area.left() + k as f32 * (cw + gap), area.top()), Vec2::new(cw, 108.0));
        p.rect_filled(r, Rounding::same(16.0), CARD);
        p.rect_stroke(r, Rounding::same(16.0), Stroke::new(1.0, LINE));
        p.text(Pos2::new(r.left() + 24.0, r.top() + 26.0), Align2::CENTER_CENTER, *icon, ficon(15.0), ACCENT);
        p.text(Pos2::new(r.left() + 44.0, r.top() + 26.0), Align2::LEFT_CENTER, *label, fsb(12.0), MUTED);
        text_line(ui, &p, Pos2::new(r.left() + 18.0, r.top() + 58.0), Align2::LEFT_CENTER, value, fsb(15.0), TEXT, cw - 30.0);
        text_line(ui, &p, Pos2::new(r.left() + 18.0, r.top() + 84.0), Align2::LEFT_CENTER, sub, f(12.0), SUB, cw - 30.0);
    }
}

fn tiles(ui: &mut Ui, app: &App, acts: &mut Vec<A>) {
    ui.label(egui::RichText::new("WHAT CAN BE TUNED").font(fsb(11.0)).color(MUTED));
    ui.add_space(4.0);
    let w = ui.available_width();
    let gap = 14.0;
    let tw = (w - gap * 2.0) / 3.0;
    let th = 112.0;
    let pages: Vec<(Page, &str, &str, String, Color32)> = tweaks::CATS
        .iter()
        .map(|&c| {
            let (title, icon, _) = cat_info(c);
            let ts: Vec<&Tweak> = app.tweaks.iter().filter(|t| t.cat == c && !matches!(app.state(t.id), State::NotHere(_))).collect();
            let on = ts.iter().filter(|t| app.state(t.id) == State::On).count();
            let rec_open = ts.iter().filter(|t| t.level == Level::Recommended && app.state(t.id) != State::On).count();
            let sub = if rec_open > 0 { format!("{} of {} on · {} recommended left", on, ts.len(), rec_open) } else { format!("{} of {} on", on, ts.len()) };
            (Page::Cat(c), title, icon, sub, if rec_open > 0 { OPT } else { SAFE })
        })
        .chain(std::iter::once((Page::Startup, "Startup apps", "\u{E7B5}", format!("{} start with Windows", app.apps.iter().filter(|a| a.enabled).count()), MUTED)))
        .collect();
    let rows = (pages.len() as f32 / 3.0).ceil();
    let (area, _) = ui.allocate_exact_size(Vec2::new(w, th * rows + gap * (rows - 1.0)), Sense::hover());
    let p = ui.painter().clone();
    for (k, (pg, title, icon, sub, col)) in pages.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(area.left() + (k % 3) as f32 * (tw + gap), area.top() + (k / 3) as f32 * (th + gap)), Vec2::new(tw, th));
        let resp = ui.interact(r, ui.id().with(("tile", k)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let hov = resp.hovered();
        p.rect_filled(r, Rounding::same(16.0), if hov { CARD_HI } else { CARD });
        p.rect_stroke(r, Rounding::same(16.0), Stroke::new(1.0, if hov { alpha(ACCENT, 0.5) } else { LINE }));
        let ic = Rect::from_min_size(r.min + Vec2::new(16.0, 16.0), Vec2::splat(34.0));
        p.rect_filled(ic, Rounding::same(10.0), alpha(ACCENT, 0.10));
        p.text(ic.center(), Align2::CENTER_CENTER, *icon, ficon(16.0), ACCENT);
        p.text(Pos2::new(ic.right() + 12.0, ic.center().y), Align2::LEFT_CENTER, *title, fsb(15.0), TEXT);
        text_line(ui, &p, Pos2::new(r.left() + 18.0, r.top() + 82.0), Align2::LEFT_CENTER, sub, f(12.5), *col, tw - 30.0);
        if resp.clicked() {
            acts.push(A::Nav(*pg));
        }
    }
}

// ---------- category pages ----------
fn page_header(ui: &mut Ui, title: &str, icon: &str, sub: &str) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(icon).font(ficon(22.0)).color(ACCENT));
        ui.add_space(4.0);
        ui.label(egui::RichText::new(title).font(fb(26.0)).color(TEXT));
    });
    ui.add_space(2.0);
    ui.label(egui::RichText::new(sub).font(f(13.5)).color(SUB));
    ui.add_space(10.0);
}

fn cat_page(ui: &mut Ui, app: &App, c: Cat, acts: &mut Vec<A>) {
    let (title, icon, sub) = cat_info(c);
    egui::Frame::none().inner_margin(egui::Margin { left: 32.0, right: 26.0, top: 26.0, bottom: 10.0 }).show(ui, |ui| {
        page_header(ui, title, icon, sub);
        let open: Vec<&'static str> = app.tweaks.iter().filter(|t| t.cat == c && t.level == Level::Recommended && matches!(app.state(t.id), State::Off | State::Partial(_) | State::Unknown(_))).map(|t| t.id).collect();
        ui.horizontal(|ui| {
            if c != Cat::Advanced && button(ui, &format!("Apply recommended on this page  ·  {}", open.len()), Some("\u{E945}"), B::Primary, !open.is_empty() && !app.busy).clicked() {
                acts.push(A::Apply(open.clone()));
            }
            if app.busy {
                ui.label(egui::RichText::new("Working…").font(fsb(13.0)).color(ACCENT));
            }
        });
        ui.add_space(8.0);
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            for t in app.tweaks.iter().filter(|t| t.cat == c) {
                tweak_row(ui, app, t, acts);
            }
            if c == Cat::Graphics {
                if let Some(ctx) = &app.ctx {
                    if ctx.pc.gpus.iter().any(|g| g.vendor == "AMD") {
                        ui.add_space(8.0);
                        amd_card(ui, ctx, acts);
                    }
                }
            }
            ui.add_space(12.0);
        });
    });
}

fn tweak_row(ui: &mut Ui, app: &App, t: &Tweak, acts: &mut Vec<A>) {
    let st = app.state(t.id);
    let changed = app.journal.lock().map(|j| j.has(t.id)).unwrap_or(false);
    let locked = t.admin && !app.admin;
    let h = 118.0;
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
    let p = ui.painter().clone();
    let row = r.shrink2(Vec2::new(0.0, 5.0));
    let on = st == State::On;
    p.rect_filled(row, Rounding::same(14.0), if resp.hovered() { CARD_HI } else { CARD });
    p.rect_stroke(row, Rounding::same(14.0), Stroke::new(1.0, if on { alpha(SAFE, 0.35) } else { LINE }));
    let lc = level_color(t.level);
    p.rect_filled(Rect::from_min_size(Pos2::new(row.left(), row.top() + 18.0), Vec2::new(3.0, row.height() - 36.0)), Rounding::same(2.0), lc);
    let x = row.left() + 22.0;
    let right_w = 250.0;
    let tw = row.width() - 22.0 - right_w;
    let tr = text_line(ui, &p, Pos2::new(x, row.top() + 22.0), Align2::LEFT_CENTER, t.title, fsb(15.0), TEXT, tw * 0.6);
    let mut px = tr.right() + 10.0;
    let pr = pill(ui, &p, Pos2::new(px, row.top() + 22.0), Align2::LEFT_CENTER, level_name(t.level), lc, alpha(lc, 0.12), 9.5);
    px = pr.right() + 6.0;
    if t.admin {
        let pr = pill(ui, &p, Pos2::new(px, row.top() + 22.0), Align2::LEFT_CENTER, "ADMIN", if locked { OPT } else { MUTED }, alpha(if locked { OPT } else { MUTED }, 0.12), 9.5);
        px = pr.right() + 6.0;
    }
    if t.restart {
        pill(ui, &p, Pos2::new(px, row.top() + 22.0), Align2::LEFT_CENTER, "RESTART", REVIEW, alpha(REVIEW, 0.12), 9.5);
    }
    text_line(ui, &p, Pos2::new(x, row.top() + 46.0), Align2::LEFT_CENTER, t.what, f(12.5), SUB, tw);
    text_line(ui, &p, Pos2::new(x, row.top() + 66.0), Align2::LEFT_CENTER, &format!("+  {}", t.gain), f(12.5), SAFE, tw);
    text_line(ui, &p, Pos2::new(x, row.top() + 86.0), Align2::LEFT_CENTER, &format!("Catch:  {}", t.cost), f(12.5), MUTED, tw);
    // status + action
    let rx = row.right() - 18.0;
    let (status, col) = match &st {
        State::On => ("On", SAFE),
        State::Off => ("Off", MUTED),
        State::Partial(_) => ("Partly on", OPT),
        State::NotHere(_) => ("Not on this PC", DIM),
        State::Unknown(_) => ("Can't check", OPT),
    };
    let sr = pill(ui, &p, Pos2::new(rx, row.top() + 26.0), Align2::RIGHT_CENTER, status, col, alpha(col, 0.12), 11.0);
    let _ = sr;
    let note = match &st {
        State::Partial(x) | State::NotHere(x) | State::Unknown(x) => x.clone(),
        State::On if !changed => "already set this way".to_string(),
        State::On => "changed by FrameMaster".to_string(),
        State::Off => String::new(),
    };
    if !note.is_empty() {
        text_line(ui, &p, Pos2::new(rx, row.top() + 52.0), Align2::RIGHT_CENTER, &note, f(11.5), DIM, right_w - 10.0);
    }
    let mut right = Pos2::new(row.right() - 16.0, row.bottom() - 30.0);
    if matches!(st, State::Off | State::Partial(_) | State::Unknown(_)) {
        let label = if locked { "Needs admin" } else { "Apply" };
        let (clicked, r) = button_at(ui, right, ui.id().with(("apply", t.id)), label, Some(if locked { "\u{EA18}" } else { "\u{E73E}" }), if t.level == Level::Advanced { B::Danger } else { B::Primary }, !app.busy);
        if clicked {
            if locked {
                acts.push(A::Admin);
            } else if t.level == Level::Advanced {
                acts.push(A::ConfirmOne(t.id));
            } else {
                acts.push(A::Apply(vec![t.id]));
            }
        }
        right.x = r.left() - 8.0;
    }
    if changed {
        let (clicked, _) = button_at(ui, right, ui.id().with(("undo", t.id)), "Undo", Some("\u{E7A7}"), B::Ghost, !app.busy);
        if clicked {
            acts.push(A::Undo(t.id.to_string()));
        }
    }
    let full = format!("{}\n\n{}\n\n+ {}\n\nCatch: {}", t.title, t.what, t.gain, t.cost);
    let _ = resp.on_hover_text_at_pointer(full);
}

fn amd_card(ui: &mut Ui, ctx: &Ctx, acts: &mut Vec<A>) {
    card(ui, alpha(REVIEW, 0.05), |ui| {
        ui.set_width(ui.available_width());
        icon_label(ui, "\u{E946}", REVIEW, egui::RichText::new("AMD graphics settings").font(fsb(15.0)).color(TEXT));
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "AMD's settings live in AMD Software: Adrenalin Edition, and AMD doesn't let other programs change them safely yet. For the best results open it, go to Gaming > Graphics and switch on Radeon Anti-Lag (lower input lag) and, if you like, Radeon Boost or HYPR-RX.",
            )
            .font(f(13.0))
            .color(SUB),
        );
        if ctx.nvidia {
            ui.label(egui::RichText::new("Your games run on the NVIDIA chip once \"Games use the fast graphics chip\" is on, so the NVIDIA settings above are the ones that matter most.").font(f(12.5)).color(MUTED));
        }
        ui.add_space(6.0);
        let path = "C:\\Program Files\\AMD\\CNext\\CNext\\RadeonSoftware.exe";
        if win::file_exists(path) && button(ui, "Open AMD Software", Some("\u{E8A7}"), B::Ghost, true).clicked() {
            acts.push(A::OpenUrl(path.to_string()));
        }
    });
}

// ---------- confirm + results ----------
fn confirm_page(ui: &mut Ui, app: &App, acts: &mut Vec<A>) {
    let c = app.confirm.as_ref().expect("confirm");
    egui::Frame::none().inner_margin(egui::Margin { left: 36.0, right: 30.0, top: 28.0, bottom: 20.0 }).show(ui, |ui| {
        ui.label(egui::RichText::new("BEFORE ANYTHING CHANGES").font(fsb(11.0)).color(ACCENT));
        let n = c.on.len();
        let advanced: Vec<&Tweak> = c.picks.iter().filter_map(|id| app.tweak(id)).filter(|t| t.level == Level::Advanced).collect();
        let kind = if advanced.is_empty() { "recommended" } else { "advanced" };
        ui.label(egui::RichText::new(format!("{} {} {}", c.picks.len(), kind, if c.picks.len() == 1 { "change" } else { "changes" })).font(fb(30.0)).color(TEXT));
        for t in &advanced {
            card(ui, alpha(DANGER, 0.07), |ui| {
                ui.set_width(ui.available_width());
                icon_label(ui, "\u{E7BA}", DANGER, egui::RichText::new(t.title).font(fsb(15.0)).color(DANGER));
                ui.label(egui::RichText::new(t.what).font(f(13.0)).color(SUB));
                ui.label(egui::RichText::new(format!("+ {}", t.gain)).font(f(13.0)).color(SAFE));
                ui.label(egui::RichText::new(format!("Catch: {}", t.cost)).font(fsb(13.0)).color(DANGER));
                ui.label(egui::RichText::new("Tick it below only if you understand the catch. It can be undone from Changes & undo (then restart).").font(f(12.5)).color(MUTED));
            });
            ui.add_space(6.0);
        }
        ui.label(egui::RichText::new("Untick anything you'd rather keep. Every original setting is saved first, so each change can be undone later from Changes & undo.").font(f(14.0)).color(SUB));
        if app.admin && !app.restore_done {
            ui.label(egui::RichText::new("A Windows restore point is made first, as an extra safety net.").font(f(13.0)).color(MUTED));
        }
        ui.add_space(10.0);
        let footer = 64.0;
        let list_h = (ui.available_height() - footer).max(120.0);
        ui.allocate_ui(Vec2::new(ui.available_width(), list_h), |ui| {
            egui::ScrollArea::vertical().auto_shrink([false; 2]).max_height(list_h).show(ui, |ui| {
                for id in &c.picks {
                    let Some(t) = app.tweak(id) else { continue };
                    let locked = t.admin && !app.admin;
                    let on = c.on.contains(id);
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 66.0), if locked { Sense::hover() } else { Sense::click() });
                    let resp = if locked { resp.on_hover_text("Needs administrator rights: use Restart as administrator") } else { resp.on_hover_cursor(CursorIcon::PointingHand) };
                    let p = ui.painter().clone();
                    let row = r.shrink2(Vec2::new(0.0, 3.0));
                    p.rect_filled(row, Rounding::same(12.0), if resp.hovered() { CARD_HI } else if on { CARD } else { alpha(CARD, 0.45) });
                    check_box(&p, Pos2::new(row.left() + 22.0, row.center().y), on, !locked, resp.hovered());
                    let tw = row.width() - 60.0;
                    let tr = text_line(ui, &p, Pos2::new(row.left() + 46.0, row.top() + 20.0), Align2::LEFT_CENTER, t.title, fsb(14.0), if on { TEXT } else { DIM }, tw * 0.7);
                    let mut chips = Vec::new();
                    if t.restart {
                        chips.push(("needs a restart", REVIEW));
                    }
                    if locked {
                        chips.push(("needs administrator", OPT));
                    }
                    let mut px = tr.right() + 10.0;
                    for (txt, col) in chips {
                        let pr = pill(ui, &p, Pos2::new(px, row.top() + 20.0), Align2::LEFT_CENTER, txt, col, alpha(col, 0.12), 9.5);
                        px = pr.right() + 6.0;
                    }
                    let detail = match app.state(id) {
                        State::Partial(x) => format!("{}  ·  now: {}", t.gain, x),
                        _ => t.gain.to_string(),
                    };
                    text_line(ui, &p, Pos2::new(row.left() + 46.0, row.top() + 42.0), Align2::LEFT_CENTER, &detail, f(12.5), if on { SUB } else { DIM }, tw);
                    if resp.clicked() && !locked {
                        acts.push(A::ConfirmToggle(id));
                    }
                }
            });
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if button(ui, "Back", Some("\u{E72B}"), B::Ghost, true).clicked() {
                acts.push(A::CloseConfirm);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if button(ui, &format!("Apply {} now", plural(n, "change", "changes")), Some("\u{E945}"), if advanced.is_empty() { B::Primary } else { B::Danger }, n > 0 && !app.busy).clicked() {
                    acts.push(A::ConfirmGo);
                }
            });
        });
    });
}

fn results_page(ui: &mut Ui, res: &[(String, Result<String, String>)], restart_for: &[&'static str], acts: &mut Vec<A>) {
    egui::Frame::none().inner_margin(egui::Margin { left: 36.0, right: 30.0, top: 28.0, bottom: 20.0 }).show(ui, |ui| {
        let ok = res.iter().filter(|(_, r)| r.is_ok()).count();
        let bad = res.len() - ok;
        ui.label(egui::RichText::new("DONE").font(fsb(11.0)).color(SAFE));
        ui.label(egui::RichText::new(if bad == 0 { format!("{} done", plural(ok, "change", "changes")) } else { format!("{} done, {} didn't work", ok, bad) }).font(fb(30.0)).color(TEXT));
        if !restart_for.is_empty() {
            ui.add_space(6.0);
            card(ui, alpha(REVIEW, 0.07), |ui| {
                ui.set_width(ui.available_width());
                icon_label(ui, "\u{E777}", REVIEW, egui::RichText::new("Restart Windows to finish some of these changes (they are saved and take effect after the restart).").font(f(13.5)).color(REVIEW));
            });
        }
        ui.add_space(10.0);
        for (title, r) in res {
            let (icon, col, text) = match r {
                Ok(m) => ("\u{E73E}", SAFE, m.clone()),
                Err(e) => ("\u{E7BA}", OPT, e.clone()),
            };
            card(ui, CARD, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(icon).font(ficon(14.0)).color(col));
                    ui.label(egui::RichText::new(title).font(fsb(14.0)).color(TEXT));
                });
                ui.label(egui::RichText::new(text).font(f(13.0)).color(if r.is_ok() { SUB } else { OPT }));
            });
            ui.add_space(4.0);
        }
        ui.add_space(10.0);
        if button(ui, "Back", Some("\u{E72B}"), B::Primary, true).clicked() {
            acts.push(A::CloseResults);
        }
    });
}

/// Made-up startup apps for the README screenshots.
fn demo_apps() -> Vec<StartupApp> {
    let a = |name: &str, cmd: &str, enabled: bool| StartupApp {
        name: name.into(),
        command: cmd.into(),
        hive: "HKCU",
        approved_key: "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run",
        enabled,
        needs_admin: false,
    };
    vec![
        a("Chat App", "C:\\Users\\Alex\\AppData\\Local\\ChatApp\\ChatApp.exe --minimized", true),
        a("Cloud Sync", "C:\\Users\\Alex\\AppData\\Local\\CloudSync\\CloudSync.exe /background", true),
        a("Game Launcher", "C:\\Program Files (x86)\\GameLauncher\\launcher.exe -silent", true),
        a("Music Player", "C:\\Users\\Alex\\AppData\\Roaming\\MusicPlayer\\player.exe --tray", false),
        a("RGB Lighting", "C:\\Program Files\\RGB Suite\\rgb.exe --autorun", true),
        a("SecurityHealth", "%windir%\\system32\\SecurityHealthSystray.exe", true),
        a("Voice Chat", "C:\\Users\\Alex\\AppData\\Local\\VoiceChat\\Update.exe --processStart VoiceChat.exe", false),
    ]
}

// ---------- startup apps ----------
fn startup_page(ui: &mut Ui, app: &App, acts: &mut Vec<A>) {
    egui::Frame::none().inner_margin(egui::Margin { left: 32.0, right: 26.0, top: 26.0, bottom: 10.0 }).show(ui, |ui| {
        page_header(
            ui,
            "Startup apps",
            "\u{E7B5}",
            "Programs that start every time Windows does. Each one uses memory and processor time in the background. Switching one off works like Task Manager's Startup tab: the app stays installed and you can switch it back on any time.",
        );
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            if app.apps.is_empty() {
                ui.label(egui::RichText::new(if app.ctx.is_none() { "Checking…" } else { "No startup apps found." }).font(fsb(15.0)).color(SUB));
            }
            for (i, a) in app.apps.iter().enumerate() {
                let kept = startup::is_protected(a);
                let locked = kept || (a.needs_admin && !app.admin);
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 68.0), Sense::hover());
                let p = ui.painter().clone();
                let row = r.shrink2(Vec2::new(0.0, 3.0));
                p.rect_filled(row, Rounding::same(12.0), if resp.hovered() { CARD_HI } else { CARD });
                let tw = row.width() - 260.0;
                text_line(ui, &p, Pos2::new(row.left() + 20.0, row.top() + 22.0), Align2::LEFT_CENTER, &a.name, fsb(14.5), if a.enabled { TEXT } else { DIM }, tw);
                let cmd = short_path(ui, a.command.trim_matches('"'), f(12.0), tw);
                text_line(ui, &p, Pos2::new(row.left() + 20.0, row.top() + 44.0), Align2::LEFT_CENTER, &cmd, f(12.0), MUTED, tw);
                let (txt, col) = if kept { ("Part of Windows or a driver: kept", MUTED) } else if a.enabled { ("Starts with Windows", SAFE) } else { ("Off", DIM) };
                p.text(Pos2::new(row.right() - 150.0, row.center().y), Align2::RIGHT_CENTER, txt, f(12.5), col);
                // switch
                let sw = Rect::from_center_size(Pos2::new(row.right() - 60.0, row.center().y), Vec2::new(52.0, 28.0));
                let s = ui.interact(sw, ui.id().with(("sw", i)), if locked { Sense::hover() } else { Sense::click() });
                let s = if kept {
                    s.on_hover_text("This belongs to Windows or a device driver (for example the Windows Security icon or audio jack detection), so FrameMaster leaves it alone")
                } else if locked {
                    s.on_hover_text("This one is set for all users: needs administrator")
                } else {
                    s.on_hover_cursor(CursorIcon::PointingHand)
                };
                p.rect_filled(sw, Rounding::same(14.0), if locked { Color32::from_rgb(34, 40, 54) } else if a.enabled { ACCENT } else { Color32::from_rgb(40, 46, 62) });
                if locked {
                    p.text(Pos2::new(sw.left() - 16.0, sw.center().y), Align2::CENTER_CENTER, "\u{E72E}", ficon(12.0), DIM);
                }
                let knob = if a.enabled { sw.right() - 14.0 } else { sw.left() + 14.0 };
                p.circle_filled(Pos2::new(knob, sw.center().y), 10.0, if locked { DIM } else { TEXT });
                if s.clicked() && !app.busy {
                    acts.push(A::StartupSet(i, !a.enabled));
                }
            }
        });
    });
}

// ---------- changes & undo ----------
fn changes_page(ui: &mut Ui, app: &App, acts: &mut Vec<A>) {
    let entries = app.journal.lock().map(|j| j.entries.clone()).unwrap_or_default();
    let ids = app.journal.lock().map(|j| j.tweaks()).unwrap_or_default();
    egui::Frame::none().inner_margin(egui::Margin { left: 32.0, right: 26.0, top: 26.0, bottom: 10.0 }).show(ui, |ui| {
        page_header(ui, "Changes & undo", "\u{E81C}", "Everything FrameMaster has changed on this PC. Undo puts back exactly what was there before, one change or all of them.");
        if !ids.is_empty() && button(ui, "Undo everything", Some("\u{E7A7}"), B::Ghost, !app.busy).clicked() {
            acts.push(A::UndoAll);
        }
        ui.add_space(8.0);
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            if ids.is_empty() {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new("\u{E73E}").font(ficon(36.0)).color(alpha(ACCENT, 0.6)));
                    ui.label(egui::RichText::new("Nothing changed yet. Everything you apply shows up here with an Undo button.").font(fsb(15.0)).color(SUB));
                });
            }
            for id in &ids {
                let parts: Vec<&crate::journal::Entry> = entries.iter().filter(|e| &e.tweak == id).collect();
                let when = parts.first().and_then(|e| e.when.parse::<i64>().ok()).map(|s| win::date_str(s * 10_000_000 + 116_444_736_000_000_000)).unwrap_or_default();
                let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 64.0), Sense::hover());
                let p = ui.painter().clone();
                let row = r.shrink2(Vec2::new(0.0, 3.0));
                p.rect_filled(row, Rounding::same(12.0), CARD);
                text_line(ui, &p, Pos2::new(row.left() + 20.0, row.top() + 22.0), Align2::LEFT_CENTER, &app.title_of(id), fsb(14.5), TEXT, row.width() - 200.0);
                text_line(
                    ui,
                    &p,
                    Pos2::new(row.left() + 20.0, row.top() + 42.0),
                    Align2::LEFT_CENTER,
                    &format!("Changed {}  ·  {} saved so it can be put back", when, plural(parts.len(), "setting", "settings")),
                    f(12.0),
                    MUTED,
                    row.width() - 200.0,
                );
                let (clicked, _) = button_at(ui, Pos2::new(row.right() - 14.0, row.center().y), ui.id().with(("cu", id.as_str())), "Undo", Some("\u{E7A7}"), B::Ghost, !app.busy);
                if clicked {
                    acts.push(A::Undo(id.clone()));
                }
            }
        });
    });
}

// ---------- settings ----------
fn settings_page(ui: &mut Ui, app: &App, acts: &mut Vec<A>) {
    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
        egui::Frame::none().inner_margin(egui::Margin { left: 32.0, right: 26.0, top: 26.0, bottom: 20.0 }).show(ui, |ui| {
            page_header(ui, "Settings", "\u{E713}", "Updates and information.");
            card(ui, CARD, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new("Updates").font(fsb(16.0)).color(TEXT));
                if app.embedded {
                    ui.label(egui::RichText::new(format!("FrameMaster {} is part of MasterSuite, which keeps itself and all its tools up to date (MasterSuite > Settings).", update::VERSION)).font(f(13.5)).color(SUB));
                    return;
                }
                ui.label(
                    egui::RichText::new(format!(
                        "You have FrameMaster {}. New versions come from github.com/{} once it is published there; they are checked against their published fingerprint (SHA-256) and install the next time you open FrameMaster.",
                        update::VERSION,
                        update::REPO
                    ))
                    .font(f(13.5))
                    .color(SUB),
                );
                ui.add_space(8.0);
                let st = app.up_status();
                let (txt, col) = match &st {
                    update::Status::Idle => ("Not checked yet".to_string(), MUTED),
                    update::Status::Checking => ("Checking GitHub…".to_string(), ACCENT),
                    update::Status::UpToDate => ("You have the newest version".to_string(), SAFE),
                    update::Status::Downloading(v) => (format!("Downloading version {v}…"), ACCENT),
                    update::Status::Ready(v) => (format!("Version {v} is ready to install"), ACCENT),
                    update::Status::Failed(e) => (format!("Could not check: {e}"), OPT),
                };
                ui.label(egui::RichText::new(txt).font(fsb(14.0)).color(col));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if let update::Status::Ready(_) = st {
                        if button(ui, "Restart to update", Some("\u{E72C}"), B::Primary, !app.busy).clicked() {
                            acts.push(A::RestartUpdate);
                        }
                    } else if button(ui, "Check for updates", Some("\u{E895}"), B::Primary, true).clicked() {
                        acts.push(A::CheckUpdate);
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Check automatically when FrameMaster starts").font(f(13.5)).color(TEXT));
                    if button(ui, "On", None, B::Chip(app.auto_update), true).clicked() {
                        acts.push(A::SetAuto(true));
                    }
                    if button(ui, "Off", None, B::Chip(!app.auto_update), true).clicked() {
                        acts.push(A::SetAuto(false));
                    }
                });
            });
            ui.add_space(14.0);
            card(ui, CARD, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new("About").font(fsb(16.0)).color(TEXT));
                ui.label(
                    egui::RichText::new("FrameMaster only changes settings Windows, your graphics driver and your power plan already offer, saves every original first, and can undo each change. It sends nothing anywhere; the only thing it contacts is GitHub, to look for updates.")
                        .font(f(13.5))
                        .color(SUB),
                );
            });
        });
    });
}

// ---------- inside MasterSuite ----------
/// What an app inside MasterSuite asks the suite to do (the suite checks nothing else is busy first).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuiteAsk {
    RestartAsAdmin,
}

impl App {
    /// Make this app's colours the active ones (when its tab is shown).
    pub fn activate(&self, ctx: &egui::Context) {
        apply_style(ctx);
    }
    /// Keep background work moving while another tab is shown.
    pub fn background(&mut self, ctx: &egui::Context) {
        self.poll(ctx);
    }
    /// What it's in the middle of, if anything (closing or restarting must wait).
    pub fn busy_reason(&self) -> Option<String> {
        if self.busy {
            Some("applying changes".into())
        } else if self.loading {
            Some("checking your PC".into())
        } else {
            None
        }
    }
    /// Why Windows needs a restart to finish the changes made this session.
    pub fn restart_needed(&self) -> Option<String> {
        if self.restart_for.is_empty() {
            return None;
        }
        Some(self.restart_for.iter().map(|id| self.title_of(id)).collect::<Vec<_>>().join(", "))
    }
    pub fn take_ask(&mut self) -> Option<SuiteAsk> {
        self.ask.take()
    }
}
