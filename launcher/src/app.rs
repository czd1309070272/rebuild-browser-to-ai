//! The window: a sidebar and management pages.

use crate::config::Config;
use crate::files::{self, EvDir, SkillState, Step};
use crate::kit::{self, Icon, bold, mono};
use crate::run;
use crate::theme::*;
use eframe::egui::{self, Color32, Margin, RichText, Stroke, vec2};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab {
    Sessions,
    Remote,
    Memory,
    Options,
    Connect,
    Evidence,
    Audit,
    Plugins,
    Logs,
}

#[derive(Clone)]
struct Sess {
    name: String,
    pid: String,
    dev: bool,
    pictures: bool,
    /// the page it is on
    at: Option<String>,
    evidence: Option<bool>,
    /// not answering for a moment: starting up, or in the middle of a command
    busy: bool,
}

/// What is known about one other computer.
#[derive(Clone, Default)]
struct RInfo {
    online: bool,
    hello: String,
    sessions: Vec<String>,
}

#[derive(serde::Deserialize)]
struct Discovered {
    id: String,
    name: String,
    addresses: Vec<std::net::SocketAddr>,
}

enum Msg {
    Runs(u64, Result<Vec<EvDir>, String>),
    Steps(u64, Result<Vec<Step>, String>),
    Shot(PathBuf, bool),
    Paired,
    Scan(Result<Vec<Discovered>, String>),
    Sessions(Vec<Sess>),
    Note(String),
    Remote(String, RInfo),
    Server(bool),
    MemLocal(Vec<files::MemHost>),
    MemRemote(String, Result<Vec<files::MemHost>, String>),
}

pub struct App {
    ctx: egui::Context,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    cfg: Config,
    speed: crate::speed::Speed,
    allowlist: crate::allowlist::Editor,
    tab: Tab,
    plugins: crate::plugins::Panel,
    sessions: Vec<Sess>,
    asked: bool,
    last_refresh: Option<Instant>,
    working: usize,
    note: (String, Instant),
    copied: Option<(String, Instant)>,
    remotes: Vec<files::RemoteRow>,
    rinfo: HashMap<String, RInfo>,
    last_remote: Option<Instant>,
    trusted_ids: std::collections::HashSet<String>,
    scanning: bool,
    scan: Option<Result<Vec<Discovered>, String>>,
    selected: Option<String>,
    r_name: String,
    r_addr: String,
    r_token: String,
    proxy_fields: [String; 6],
    tunnel_edit: Option<(String, [String; 5])>,
    server_up: bool,
    show_token: bool,
    /// whose evidence the evidence page shows: None is this computer
    ev_source: Option<String>,
    ev_epoch: u64,
    ev_loading: bool,
    pending_shots: std::collections::HashSet<PathBuf>,
    /// where a new session is started: None is this computer
    new_target: Option<String>,
    /// computers being asked right now (one question at a time each)
    rbusy: std::collections::HashSet<String>,
    skill_note: String,
    dirs: Vec<EvDir>,
    dir_sel: Option<usize>,
    steps: Vec<Step>,
    step_sel: Option<usize>,
    textures: HashMap<PathBuf, Option<egui::TextureHandle>>,
    logs: Vec<PathBuf>,
    log_sel: Option<usize>,
    log_text: String,
    mem_local: Vec<files::MemHost>,
    mem_remote: HashMap<String, Result<Vec<files::MemHost>, String>>,
    mem_asked: bool,
    audit_all: Vec<files::AuditEntry>,
    audit_filter: Option<String>,
    audit_page: usize,
    audit_sel: Option<usize>,
    // development aid: AIB_LAUNCHER_SHOT=file.png [AIB_LAUNCHER_TAB=0..8] [AIB_LAUNCHER_SHOT_SECS=1.5] saves this window's own picture and exits
    shot: Option<(PathBuf, Instant, f32, bool)>,
}

impl App {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = channel();
        let mut app = Self {
            ctx,
            tx,
            rx,
            cfg: Config::load(),
            speed: crate::speed::Speed::load(),
            allowlist: crate::allowlist::Editor::load(),
            tab: Tab::Sessions,
            plugins: Default::default(),
            sessions: Vec::new(),
            asked: false,
            last_refresh: None,
            working: 0,
            note: (String::new(), Instant::now()),
            copied: None,
            remotes: Vec::new(),
            rinfo: HashMap::new(),
            last_remote: None,
            trusted_ids: files::trusted_pairing_ids(),
            scanning: false,
            scan: None,
            selected: None,
            r_name: String::new(),
            r_addr: String::new(),
            r_token: String::new(),
            proxy_fields: Default::default(),
            tunnel_edit: None,
            server_up: false,
            show_token: false,
            ev_source: None,
            ev_epoch: 0,
            ev_loading: false,
            pending_shots: Default::default(),
            new_target: None,
            rbusy: Default::default(),
            skill_note: String::new(),
            dirs: Vec::new(),
            dir_sel: None,
            steps: Vec::new(),
            step_sel: None,
            textures: HashMap::new(),
            logs: Vec::new(),
            log_sel: None,
            log_text: String::new(),
            mem_local: Vec::new(),
            mem_remote: HashMap::new(),
            mem_asked: false,
            audit_all: Vec::new(),
            audit_filter: None,
            audit_page: 0,
            audit_sel: None,
            shot: std::env::var_os("AIB_LAUNCHER_SHOT").map(|p| {
                let secs = std::env::var("AIB_LAUNCHER_SHOT_SECS").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(1.5);
                (PathBuf::from(p), Instant::now(), secs, false)
            }),
        };
        // development aid: AIB_LAUNCHER_SOURCE=<computer> opens the evidence page on that computer's trail
        app.remotes = files::remotes();
        app.ev_source = std::env::var("AIB_LAUNCHER_SOURCE").ok().filter(|s| !s.is_empty());
        if let Some(t) = std::env::var("AIB_LAUNCHER_TAB").ok().and_then(|v| v.parse::<usize>().ok()) {
            app.go([Tab::Sessions, Tab::Options, Tab::Connect, Tab::Evidence, Tab::Logs, Tab::Remote, Tab::Memory, Tab::Audit, Tab::Plugins].get(t).copied().unwrap_or(Tab::Sessions));
        }
        if let Some(r) = std::env::var("AIB_LAUNCHER_RUN").ok().and_then(|v| v.parse::<usize>().ok()) {
            // development aid: open the evidence page on this run (0 = newest)
            app.dir_sel = Some(r);
            app.load_evidence();
        }
        app.remotes = files::remotes();
        app.refresh();
        app
    }

    fn go(&mut self, t: Tab) {
        self.tab = t;
        match t {
            Tab::Remote => self.refresh_remotes(),
            Tab::Memory => self.load_memory(),
            Tab::Audit => self.load_audit(),
            Tab::Plugins => self.plugins.refresh(self.exe(), &self.ctx),
            Tab::Evidence => self.load_evidence(),
            Tab::Logs => {
                self.logs = files::logs();
                self.log_sel = if self.logs.is_empty() { None } else { Some(0) };
                self.log_text = self.log_sel.map(|i| files::tail(&self.logs[i], 300)).unwrap_or_default();
            }
            _ => {}
        }
    }

    fn exe(&self) -> Option<PathBuf> {
        run::find_exe(&self.cfg.exe)
    }

    fn say(&mut self, s: impl Into<String>) {
        self.note = (s.into(), Instant::now());
    }

    /// Run `aib args` on another thread; the answer comes back as a note, then the session list is read again.
    fn spawn(&mut self, args: Vec<String>, env: Vec<(String, String)>, what: &str) {
        let Some(exe) = self.exe() else {
            self.say("找不到 aib.exe：在“接入”页填写它的路径");
            return;
        };
        self.working += 1;
        self.say(format!("{what}…"));
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let what = what.to_string();
        std::thread::spawn(move || {
            let a: Vec<&str> = args.iter().map(String::as_str).collect();
            let (ok, out) = run::aib(&exe, &a, &env);
            let first = out.lines().next().unwrap_or("").chars().take(160).collect::<String>();
            if ok && (a.starts_with(&["remote", "proxy"]) || a.starts_with(&["remote", "pair"]) || a.starts_with(&["remote", "pair-trusted"])) {
                let _ = tx.send(Msg::Paired);
            }
            let _ = tx.send(Msg::Note(if ok { format!("{what}：完成") } else { format!("{what}：失败 {first}") }));
            let _ = tx.send(Msg::Sessions(read_sessions(&exe)));
            ctx.request_repaint();
        });
    }

    fn refresh(&mut self) {
        self.last_refresh = Some(Instant::now());
        let Some(exe) = self.exe() else { return };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Sessions(read_sessions(&exe)));
            ctx.request_repaint();
        });
    }

    fn pump(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Sessions(mut s) => {
                    // a busy session keeps what was known about it
                    for n in s.iter_mut().filter(|n| n.busy) {
                        if let Some(old) = self.sessions.iter().find(|o| o.name == n.name) {
                            let busy = n.busy;
                            *n = old.clone();
                            n.busy = busy;
                        }
                    }
                    self.sessions = s;
                    self.asked = true;
                }
                Msg::Remote(name, info) => {
                    self.rbusy.remove(&name);
                    self.rinfo.insert(name, info);
                }
                Msg::Runs(epoch, result) if epoch == self.ev_epoch => {
                    self.ev_loading = false;
                    match result {
                        Ok(dirs) => {
                            self.dirs = dirs;
                            self.select_run();
                        }
                        Err(e) => self.say(format!("读取远程证据失败：{e}")),
                    }
                }
                Msg::Steps(epoch, result) if epoch == self.ev_epoch => {
                    self.ev_loading = false;
                    match result {
                        Ok(steps) => {
                            self.steps = steps;
                            self.step_sel = self.steps.len().checked_sub(1);
                        }
                        Err(e) => self.say(format!("读取远程步骤失败：{e}")),
                    }
                }
                Msg::Runs(..) | Msg::Steps(..) => {} // device or run changed
                Msg::Shot(path, ok) => {
                    self.pending_shots.remove(&path);
                    if !ok { self.textures.insert(path, None); }
                }
                Msg::Paired => {
                    self.proxy_fields = Default::default();
                    self.selected = None;
                    self.r_addr.clear();
                    self.r_name.clear();
                    self.last_remote = None;
                }
                Msg::Scan(result) => {
                    self.trusted_ids = files::trusted_pairing_ids();
                    self.scanning = false;
                    self.scan = Some(result);
                }
                Msg::Server(up) => self.server_up = up,
                Msg::MemLocal(h) => {
                    self.mem_local = h;
                    self.mem_asked = true;
                }
                Msg::MemRemote(name, res) => {
                    self.mem_remote.insert(name, res);
                }
                Msg::Note(n) => {
                    self.working = self.working.saturating_sub(1);
                    self.note = (n, Instant::now());
                }
            }
        }
        if matches!(self.tab, Tab::Remote | Tab::Sessions) && self.last_remote.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            self.refresh_remotes();
        }
        // the list follows what happens outside the launcher too
        if self.last_refresh.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            self.refresh();
        }
        self.ctx.request_repaint_after(Duration::from_secs(1));
    }

    /// Ask every known computer (and this one's own server) how they are, on other threads.
    fn refresh_remotes(&mut self) {
        self.last_remote = Some(Instant::now());
        self.remotes = files::remotes();
        let Some(exe) = self.exe() else { return };
        for r in &self.remotes {
            if !self.rbusy.insert(r.name.clone()) {
                continue; // still waiting for the last answer
            }
            let (name, exe, tx, ctx) = (r.name.clone(), exe.clone(), self.tx.clone(), self.ctx.clone());
            std::thread::spawn(move || {
                let (ok, hello) = run::aib(&exe, &["remote", "ping", &name], &[]);
                let sessions = if ok {
                    run::aib(&exe, &["--remote", &name, "status"], &[]).1.lines().filter(|l| l.contains(": running (") || l.contains(": busy (")).map(str::to_string).collect()
                } else {
                    Vec::new()
                };
                let _ = tx.send(Msg::Remote(name, RInfo { online: ok, hello: hello.lines().next().unwrap_or("").to_string(), sessions }));
                ctx.request_repaint();
            });
        }
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let listen = files::server_info().map(|s| s.listen);
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Server(listen.is_some_and(|l| files::server_up(&l))));
            ctx.request_repaint();
        });
    }

    /// This computer's site memory, read straight off disk; every known remote's, asked for on its
    /// own thread (it is a network call, and more than one computer may be checked at once).
    fn load_memory(&mut self) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let hosts = files::memory_hosts();
            let _ = tx.send(Msg::MemLocal(hosts));
            ctx.request_repaint();
        });
        for r in self.remotes.clone() {
            let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
            std::thread::spawn(move || {
                let res = files::remote_memory(&r);
                let _ = tx.send(Msg::MemRemote(r.name.clone(), res));
                ctx.request_repaint();
            });
        }
    }

    /// Re-reads the audit log, keeping the current machine filter; the file is capped by the
    /// writer, so reading it whole and paging in memory is cheap enough.
    fn load_audit(&mut self) {
        self.audit_all = files::audit_all(self.audit_filter.as_deref());
        self.audit_page = 0;
        self.audit_sel = None;
    }

    fn load_evidence(&mut self) {
        self.remotes = files::remotes();
        self.ev_epoch += 1;
        self.ev_loading = false;
        self.steps.clear();
        self.step_sel = None;
        self.textures.retain(|_, t| t.is_some());
        if let Some(name) = &self.ev_source {
            self.dirs.clear();
            let Some(r) = self.remotes.iter().find(|r| &r.name == name).cloned() else { return };
            let (tx, ctx, epoch) = (self.tx.clone(), self.ctx.clone(), self.ev_epoch);
            self.ev_loading = true;
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Runs(epoch, files::remote_runs(&r)));
                ctx.request_repaint();
            });
        } else {
            self.dirs = files::evidence_dirs();
            self.select_run();
        }
    }

    fn select_run(&mut self) {
        if self.dir_sel.is_none_or(|i| i >= self.dirs.len()) {
            self.dir_sel = if self.dirs.is_empty() { None } else { Some(0) };
        }
        self.load_steps();
    }

    fn load_steps(&mut self) {
        self.ev_epoch += 1;
        self.ev_loading = false;
        self.steps.clear();
        self.step_sel = None;
        let Some(d) = self.dir_sel.and_then(|i| self.dirs.get(i)) else { return };
        if let Some(name) = &self.ev_source {
            let Some(r) = self.remotes.iter().find(|r| &r.name == name).cloned() else { return };
            let (tx, ctx, epoch, run) = (self.tx.clone(), self.ctx.clone(), self.ev_epoch, d.name.clone());
            self.ev_loading = true;
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Steps(epoch, files::remote_steps(&r, &run)));
                ctx.request_repaint();
            });
        } else {
            self.steps = files::steps(&d.path);
            self.step_sel = self.steps.len().checked_sub(1);
        }
    }

    fn texture(&mut self, path: &PathBuf) -> Option<egui::TextureHandle> {
        if !self.textures.contains_key(path) {
            if self.pending_shots.contains(path) { return None }
            if self.ev_source.is_some() && !path.exists() {
                self.pending_shots.insert(path.clone());
                let (tx, ctx, p, remotes) = (self.tx.clone(), self.ctx.clone(), path.clone(), self.remotes.clone());
                std::thread::spawn(move || {
                    files::ensure_remote_shot(&p, &remotes);
                    let ok = p.exists();
                    let _ = tx.send(Msg::Shot(p, ok));
                    ctx.request_repaint();
                });
                return None;
            }
            let tex = std::fs::read(path).ok().and_then(|b| image::load_from_memory(&b).ok()).map(|img| {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                self.ctx.load_texture(path.display().to_string(), egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()), egui::TextureOptions::LINEAR)
            });
            if self.textures.len() > 24 {
                self.textures.clear();
            }
            self.textures.insert(path.clone(), tex);
        }
        self.textures.get(path).cloned().flatten()
    }

        fn take_picture(&mut self, ctx: &egui::Context) {
        let Some((path, started, secs, sent)) = self.shot.as_mut() else { return };
        if !*sent && started.elapsed().as_secs_f32() >= *secs {
            *sent = true;
            let (path, c2) = (path.clone(), ctx.clone());
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                let [w, h] = img.resolution();
                let _ = image::save_buffer(&path, img.as_raw(), w as u32, h as u32, image::ColorType::Rgba8);
                c2.send_viewport_cmd(egui::ViewportCommand::Close);
            })));
        }
    }

    fn mode_pills(&self) -> Vec<(&'static str, Color32)> {
        let mut v = vec![if self.cfg.headed { ("可见窗口", ACCENT) } else { ("后台无界面", MUTED) }];
        if self.cfg.dev {
            v.push(("开发模式", WARN));
        }
        if self.cfg.vision {
            v.push(("截图", ACCENT2));
        }
        v.push(if self.cfg.temp_profile { ("临时配置", MUTED) } else { ("保存登录", GOOD) });
        v.push(if self.cfg.evidence { ("记录证据", GOOD) } else { ("不记录证据", MUTED) });
        v
    }
}

fn read_sessions(exe: &std::path::Path) -> Vec<Sess> {
    let (_, out) = run::aib(exe, &["status"], &[]);
    out.lines().filter_map(parse_line).collect()
}

/// "name: running (pid 1, at https://..., evidence on)" or "name: busy (...)".
fn parse_line(l: &str) -> Option<Sess> {
    // a session that is starting or in the middle of a command does not answer for a moment
    if let Some((name, _)) = l.split_once(": busy (") {
        return Some(Sess { name: name.to_string(), pid: String::new(), dev: false, pictures: false, at: None, evidence: None, busy: true });
    }
    let (name, rest) = l.split_once(": running (")?;
    let rest = rest.trim_end_matches(')');
    let parts: Vec<&str> = rest.split(", ").collect();
    Some(Sess {
        name: name.to_string(),
        pid: parts.first().map(|p| p.trim_start_matches("pid ").to_string()).unwrap_or_default(),
        dev: parts.contains(&"development mode"),
        pictures: parts.contains(&"pictures on"),
        at: parts.iter().find_map(|p| p.strip_prefix("at ").map(str::to_string)),
        evidence: parts.iter().find_map(|p| match *p {
            "evidence on" => Some(true),
            "evidence off" => Some(false),
            _ => None,
        }),
        busy: false,
    })
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.pump();
        self.take_picture(ui.ctx());

        egui::Panel::left("nav")
            .resizable(false)
            .exact_size(212.0)
            .frame(egui::Frame::new().fill(SIDE).inner_margin(Margin::symmetric(14, 18)))
            .show(ui, |ui| {
                kit::brand(ui);
                let compact = ui.available_height() < 540.0;
                if compact {
                    ui.spacing_mut().item_spacing.y = 1.0;
                }
                ui.add_space(if compact { 8.0 } else { 22.0 });
                let total = self.sessions.len() + self.rinfo.values().map(|i| i.sessions.len()).sum::<usize>();
                let n = total.to_string();
                let items = [
                    (Tab::Sessions, Icon::Sessions, "会话", if total == 0 { None } else { Some(n.as_str()) }),
                    (Tab::Remote, Icon::Remote, "远程", None),
                    (Tab::Memory, Icon::Memory, "记忆", None),
                    (Tab::Options, Icon::Options, "选项", None),
                    (Tab::Connect, Icon::Connect, "接入", None),
                    (Tab::Evidence, Icon::Evidence, "证据", None),
                    (Tab::Plugins, Icon::Connect, "插件", None),
                    (Tab::Audit, Icon::Audit, "审计", None),
                    (Tab::Logs, Icon::Logs, "日志", None),
                ];
                for (t, icon, label, badge) in items {
                    if kit::nav_item(ui, icon, label, self.tab == t, badge).clicked() {
                        self.go(t);
                    }
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    let found = self.exe();
                    ui.horizontal(|ui| {
                        kit::status_dot(ui, if found.is_some() { GOOD } else { BAD }, false);
                        ui.label(RichText::new(if found.is_some() { "aib 已就绪" } else { "找不到 aib.exe" }).size(13.0).color(MUTED));
                    });
                    if let Some(p) = &found && ui.available_height() >= 18.0 {
                        let s = p.display().to_string();
                        let short: String = if s.chars().count() > 30 { format!("…{}", s.chars().skip(s.chars().count() - 28).collect::<String>()) } else { s };
                        ui.label(mono(short, 11.0).color(DIM));
                    }
                });
            });

        egui::Panel::bottom("status")
            .resizable(false)
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin::symmetric(26, 4)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if self.working > 0 {
                        ui.spinner();
                    }
                    let fresh = self.note.1.elapsed() < Duration::from_secs(20);
                    ui.label(RichText::new(if fresh { self.note.0.as_str() } else { "" }).size(13.0).color(MUTED));
                });
            });

        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(Margin::symmetric(30, 20))).show(ui, |ui| match self.tab {
            // these two fill the window and scroll inside their own lists
            Tab::Evidence => self.evidence_tab(ui),
            Tab::Logs => self.logs_tab(ui),
            _ => {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(1040.0));
                    match self.tab {
                    Tab::Sessions => self.sessions_tab(ui),
                    Tab::Options => self.options_tab(ui),
                    Tab::Remote => self.remote_tab(ui),
                    Tab::Memory => self.memory_tab(ui),
                    Tab::Audit => self.audit_tab(ui),
                    Tab::Plugins => self.plugins.show(ui, self.exe()),
                    _ => self.connect_tab(ui),
                    }
                });
            }
        });
    }
}

fn stat(ui: &mut egui::Ui, width: f32, label: &str, value: &str, color: Color32) {
    ui.allocate_ui_with_layout(vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
        kit::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(RichText::new(label).size(12.5).color(MUTED));
            ui.label(bold(value, 22.0).color(color));
        });
    });
}

impl App {
    fn sessions_tab(&mut self, ui: &mut egui::Ui) {
        kit::page_title(ui, "会话", "每个会话是一个独立的浏览器，AI 通过 aib 使用它们。");
        let w = (ui.available_width() - 2.0 * ui.spacing().item_spacing.x) / 3.0 - 3.0;
        let others: Vec<(String, bool, Vec<Sess>)> = self
            .remotes
            .iter()
            .map(|r| {
                let info = self.rinfo.get(&r.name);
                (r.name.clone(), info.is_some_and(|i| i.online), info.map(|i| i.sessions.iter().filter_map(|l| parse_line(l)).collect()).unwrap_or_default())
            })
            .collect();
        let running = self.sessions.len() + others.iter().map(|o| o.2.len()).sum::<usize>();
        let on = self.sessions.iter().chain(others.iter().flat_map(|o| o.2.iter())).filter(|s| s.evidence == Some(true)).count();
        ui.horizontal_top(|ui| {
            stat(ui, w, "运行中的会话", &running.to_string(), if running > 0 { ACCENT } else { MUTED });
            stat(ui, w, "证据记录", if running == 0 { "—" } else if on == running { "全部开启" } else if on == 0 { "全部关闭" } else { "部分开启" }, if on > 0 { GOOD } else { MUTED });
            stat(ui, w, "新会话的模式", if self.cfg.headed { "可见窗口" } else { "后台无界面" }, TEXT);
        });

        kit::caption(ui, "运行中");
        let mut stop: Option<String> = None;
        let mut evidence: Option<(String, bool)> = None;
        if self.sessions.is_empty() && others.iter().any(|o| !o.2.is_empty()) {
            // the sessions are on the other computers: no need for the big empty card
            kit::card(ui, |ui| {
                ui.label(RichText::new("这台电脑上没有会话在运行").color(MUTED));
            });
        } else if self.sessions.is_empty() {
            kit::card(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(14.0);
                    ui.label(bold(if self.asked { "现在没有会话在运行" } else { "读取中…" }, 17.0));
                    ui.label(RichText::new("AI 第一次用 aib 时会自动创建；你也可以在下面先建一个。").color(MUTED));
                    ui.label(mono(format!("会话目录  {}", files::daemon_dir().display()), 11.5).color(DIM));
                    ui.add_space(14.0);
                });
            });
        }
        for s in &self.sessions {
            kit::card(ui, |ui| {
                ui.horizontal(|ui| {
                    kit::status_dot(ui, GOOD, true);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.horizontal(|ui| {
                            ui.label(bold(&s.name, 18.0));
                            if s.busy {
                                kit::pill(ui, "忙碌中", WARN);
                            }
                            if s.dev {
                                kit::pill(ui, "开发模式", WARN);
                            }
                            if s.pictures {
                                kit::pill(ui, "截图", ACCENT2);
                            }
                        });
                        ui.label(mono(if s.pid.is_empty() { "正在启动，或在执行命令".to_string() } else { format!("pid {}", s.pid) }, 12.0).color(DIM));
                        if let Some(at) = &s.at {
                            ui.add(egui::Label::new(RichText::new(format!("正在看  {at}")).size(13.0).color(MUTED)).truncate());
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if kit::btn_danger(ui, "关闭").clicked() {
                            stop = Some(s.name.clone());
                        }
                        if let Some(on) = s.evidence {
                            if kit::btn(ui, if on { "证据 开" } else { "证据 关" }).on_hover_text("每步改变页面后存一张截图和一行日志，点一下切换").clicked() {
                                evidence = Some((s.name.clone(), !on));
                            }
                        }
                    });
                });
            });
        }
        if let Some(n) = stop {
            self.spawn(vec!["stop".into(), "--session".into(), n.clone()], vec![], &format!("关闭 {n}"));
        }
        if let Some((n, on)) = evidence {
            let mode = if on { "on" } else { "off" };
            self.spawn(vec!["evidence".into(), mode.into(), "--session".into(), n.clone()], vec![], &format!("{n} 证据记录 {mode}"));
        }

        // the sessions on the other computers
        let mut r_stop: Option<(String, String)> = None;
        let mut r_evidence: Option<(String, String, bool)> = None;
        for (rname, online, sess) in &others {
            if sess.is_empty() && *online {
                continue;
            }
            let readonly = self.remotes.iter().any(|r| r.name == *rname && r.tunnel.get("proxy").is_some());
            kit::caption(ui, &format!("{rname}（远程）"));
            if !*online {
                kit::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        kit::status_dot(ui, BAD, false);
                        ui.label(RichText::new("连接不可用，请到「远程」查看线路状态").color(WARN));
                    });
                });
                continue;
            }
            for s in sess {
                kit::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        kit::status_dot(ui, GOOD, true);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.horizontal(|ui| {
                                ui.label(bold(&s.name, 18.0));
                                if s.busy {
                                    kit::pill(ui, "忙碌中", WARN);
                                }
                                if s.dev {
                                    kit::pill(ui, "开发模式", WARN);
                                }
                                if s.pictures {
                                    kit::pill(ui, "截图", ACCENT2);
                                }
                            });
                            if let Some(at) = &s.at {
                                ui.add(egui::Label::new(RichText::new(format!("正在看  {at}")).size(13.0).color(MUTED)).truncate());
                            }
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if readonly {
                                kit::pill(ui, "SSH 只读", MUTED);
                                return;
                            }
                            if kit::btn_danger(ui, "关闭").clicked() {
                                r_stop = Some((rname.clone(), s.name.clone()));
                            }
                            if let Some(on) = s.evidence {
                                if kit::btn(ui, if on { "证据 开" } else { "证据 关" }).clicked() {
                                    r_evidence = Some((rname.clone(), s.name.clone(), !on));
                                }
                            }
                        });
                    });
                });
            }
        }
        if let Some((r, n)) = r_stop {
            self.spawn(vec!["--remote".into(), r.clone(), "stop".into(), "--session".into(), n.clone()], vec![], &format!("关闭 {r} 上的 {n}"));
            self.last_remote = None;
        }
        if let Some((r, n, on)) = r_evidence {
            let mode = if on { "on" } else { "off" };
            self.spawn(vec!["--remote".into(), r.clone(), "evidence".into(), mode.into(), "--session".into(), n.clone()], vec![], &format!("{r} 上 {n} 的证据记录 {mode}"));
            self.last_remote = None;
        }

        kit::caption(ui, "新建会话");
        let mut to_options = false;
        kit::card(ui, |ui| {
            ui.horizontal(|ui| {
                if !others.is_empty() {
                    ui.label(RichText::new("在").color(MUTED));
                    egui::ComboBox::from_id_salt("newtarget")
                        .width(120.0)
                        .selected_text(self.new_target.clone().unwrap_or_else(|| "这台电脑".into()))
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(self.new_target.is_none(), "这台电脑").clicked() {
                                self.new_target = None;
                            }
                            for (n, online, _) in &others {
                                if self.remotes.iter().any(|r| &r.name == n && r.tunnel.get("proxy").is_some()) { continue }
                                if *online && ui.selectable_label(self.new_target.as_deref() == Some(n.as_str()), n).clicked() {
                                    self.new_target = Some(n.clone());
                                }
                            }
                        });
                }
                ui.label(RichText::new("名称").color(MUTED));
                ui.add(egui::TextEdit::singleline(&mut self.cfg.name).desired_width(130.0).margin(Margin::symmetric(10, 7)));
                ui.label(RichText::new("打开").color(MUTED));
                ui.add(egui::TextEdit::singleline(&mut self.cfg.url).desired_width((ui.available_width() - 110.0).max(120.0)).margin(Margin::symmetric(10, 7)).font(egui::TextStyle::Monospace));
                let name_ok = !self.cfg.name.trim().is_empty() && self.cfg.name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
                ui.add_enabled_ui(name_ok && self.exe().is_some(), |ui| {
                    if kit::btn_primary(ui, "启动").clicked() {
                        self.cfg.save();
                        let mut args: Vec<String> = Vec::new();
                        if let Some(r) = &self.new_target {
                            args.extend(["--remote".to_string(), r.clone()]);
                        }
                        args.extend(["open".into(), self.cfg.url.trim().to_string(), "--session".into(), self.cfg.name.trim().to_string()]);
                        // a session on another computer is started with that computer's own settings
                        let env = if self.new_target.is_some() { Vec::new() } else { self.cfg.env() };
                        self.spawn(args, env, &format!("启动 {}", self.cfg.name.trim()));
                        self.last_remote = None;
                    }
                });
            });
            let bad_name = self.cfg.name.trim().is_empty() || !self.cfg.name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
            if bad_name {
                ui.label(RichText::new("名称只能用字母、数字、. _ -").size(12.5).color(BAD));
            }
            ui.horizontal_wrapped(|ui| {
                if self.new_target.is_some() {
                    ui.label(RichText::new("在那台电脑上，按它自己的设置启动").size(12.5).color(DIM));
                } else {
                    ui.label(RichText::new("按“选项”页的设置启动").size(12.5).color(DIM));
                    for (t, c) in self.mode_pills() {
                        kit::pill(ui, t, c);
                    }
                    if kit::btn_ghost(ui, "修改").clicked() {
                        to_options = true;
                    }
                }
            });
        });
        if to_options {
            self.go(Tab::Options);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if kit::btn_ghost(ui, "刷新").clicked() {
                self.refresh();
            }
            ui.add_enabled_ui(!self.sessions.is_empty(), |ui| {
                if kit::btn_danger(ui, "全部关闭").on_hover_text("包括别的程序正在用的会话").clicked() {
                    self.spawn(vec!["stop".into(), "--all".into()], vec![], "关闭全部会话");
                }
            });
        });
    }

    fn options_tab(&mut self, ui: &mut egui::Ui) {
        kit::page_title(ui, "选项", "速度和域名白名单对已有会话生效，其余选项对新会话生效。");
        self.speed.show(ui);
        self.allowlist.show(ui);
        let before = self.cfg.clone();
        let c = &mut self.cfg;

        kit::caption(ui, "浏览器");
        kit::card(ui, |ui| {
            option_row(ui, "可见浏览器窗口", "默认是后台无界面。打开后会话会出现一个真实的浏览器窗口，登录、验证码这类要人来做的步骤更方便。", &mut c.headed);
            ui.separator();
            option_row(ui, "临时配置，不保存登录", "每次用全新的浏览器配置，登录和 cookie 不保留。关掉则用保存下来的配置，登录会保留。", &mut c.temp_profile);
        });
        kit::caption(ui, "能力");
        kit::card(ui, |ui| {
            option_row(ui, "开发模式", "给测试自己网站用：console、network、check、evaluate、steps 等命令，用文字、选择器指定元素。别人的网站不要开。", &mut c.dev);
            ui.separator();
            option_row(ui, "截图模式", "让 AI 能看图：screenshot 和 click-at。AI 本身要能看图才有用。", &mut c.vision);
        });
        kit::caption(ui, "记录与回收");
        kit::card(ui, |ui| {
            option_row(ui, "记录证据", "每步改变页面的操作之后，在你的电脑上存一张截图和一行日志，AI 看不到。", &mut c.evidence);
            ui.separator();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(bold("空闲自动关闭", 15.5));
                    ui.label(RichText::new("会话这么久没有任何命令，就自动关掉它的浏览器。").size(13.0).color(MUTED));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(egui::DragValue::new(&mut c.idle_min).range(1..=1440).suffix(" 分钟"));
                });
            });
        });
        if self.cfg.dev && !before.dev {
            self.say("开发模式只用于测试你自己的网站（本机、内网、你名下的测试域名）");
        }
        if before.dev != self.cfg.dev
            || before.vision != self.cfg.vision
            || before.headed != self.cfg.headed
            || before.temp_profile != self.cfg.temp_profile
            || before.evidence != self.cfg.evidence
            || before.idle_min != self.cfg.idle_min
        {
            self.cfg.save();
        }
    }

    fn connect_tab(&mut self, ui: &mut egui::Ui) {
        kit::page_title(ui, "接入", "让 Claude 用上 aib：找到程序、接上 MCP、装好使用说明。");
        let exe = self.exe();

        step_head(ui, 1, "aib.exe 在哪里", "默认找和启动器同一个文件夹，找不到时在这里填路径。");
        kit::card(ui, |ui| {
            ui.horizontal(|ui| {
                let shown = exe.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
                let mut text = if self.cfg.exe.trim().is_empty() { shown } else { self.cfg.exe.clone() };
                if ui.add(egui::TextEdit::singleline(&mut text).desired_width((ui.available_width() - 90.0).max(160.0)).margin(Margin::symmetric(10, 7)).font(egui::TextStyle::Monospace)).changed() {
                    self.cfg.exe = text;
                    self.cfg.save();
                }
                if exe.is_some() {
                    kit::pill(ui, "已找到", GOOD);
                } else {
                    kit::pill(ui, "没找到", BAD);
                }
            });
        });
        let Some(exe) = exe else { return };
        let path = exe.display().to_string().trim_start_matches(r"\\?\").to_string();
        let env = self.cfg.mcp_env();

        step_head(ui, 2, "作为 MCP 服务接入", "配置里带着“选项”页的设置，复制到对应的地方就行。");
        let mut code = "claude mcp add --scope user".to_string();
        for (k, v) in &env {
            code.push_str(&format!(" --env {k}={v}"));
        }
        code.push_str(&format!(" aib -- \"{path}\" mcp"));
        let mut server = serde_json::json!({"command": path, "args": ["mcp"]});
        if !env.is_empty() {
            server["env"] = serde_json::Value::Object(env.iter().map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone()))).collect());
        }
        let desktop = serde_json::to_string_pretty(&serde_json::json!({"mcpServers": {"aib": server}})).unwrap_or_default();
        kit::code_block(ui, "Claude Code：在终端里运行一次", &code, &mut self.copied);
        kit::code_block(ui, "Claude Desktop 或别的 MCP 客户端：放进配置文件的 mcpServers", &desktop, &mut self.copied);

        step_head(ui, 3, "装上使用说明（skill）", "写了页面文本怎么读、该守哪些规矩（只读、登录交给用户等）。装到 ~/.claude/skills，路径换成这台电脑上的 aib.exe。");
        kit::card(ui, |ui| {
            for (i, s) in files::SKILLS.iter().enumerate() {
                if i > 0 {
                    ui.separator();
                }
                let state = s.state(Some(&exe));
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.horizontal(|ui| {
                            ui.label(mono(s.name, 14.0).color(ACCENT));
                            match state {
                                SkillState::Missing => kit::pill(ui, "未安装", MUTED),
                                SkillState::Current => kit::pill(ui, "已是最新", GOOD),
                                SkillState::Different => kit::pill(ui, "内容不同", WARN),
                            }
                        });
                        ui.label(RichText::new(s.what).size(13.0).color(MUTED));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let clicked = match state {
                            SkillState::Missing => kit::btn_primary(ui, "安装").clicked(),
                            SkillState::Different => kit::btn(ui, "更新（覆盖现有文件）").clicked(),
                            SkillState::Current => kit::btn_ghost(ui, "重新安装").clicked(),
                        };
                        if clicked {
                            self.skill_note = match s.install(Some(&exe)) {
                                Ok(p) => format!("已写入 {}", p.display()),
                                Err(e) => format!("写入失败：{e}"),
                            };
                        }
                    });
                });
            }
            if !self.skill_note.is_empty() {
                ui.label(mono(&self.skill_note, 12.0).color(MUTED));
            }
        });
    }

    fn remote_tab(&mut self, ui: &mut egui::Ui) {
        kit::page_title(ui, "远程", "添加要控制的电脑；它们的会话在“会话”页，证据在“证据”页。");
        let mut remove: Option<String> = None;
        kit::caption(ui, "我能控制的电脑");
        if self.remotes.is_empty() {
            kit::card(ui, |ui| {
                ui.label(RichText::new("点击下方扫描按钮，选择要配对的电脑。").color(MUTED));
            });
        }
        for r in self.remotes.clone() {
            let proxy = r.tunnel.get("proxy").is_some();
            let managed = !r.tunnel.is_null() && !proxy;
            let name = r.name;
            let (host, port) = (r.host, r.port);
            let info = self.rinfo.get(&name).cloned();
            kit::card(ui, |ui| {
                ui.horizontal(|ui| {
                    kit::status_dot(ui, match &info { Some(i) if i.online => GOOD, Some(_) => BAD, None => DIM }, info.as_ref().is_some_and(|i| i.online));
                    ui.vertical(|ui| {
                        ui.set_max_width((ui.available_width() - 182.0).max(220.0));
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.horizontal(|ui| {
                            ui.label(bold(&name, 18.0));
                            match &info {
                                _ if r.paused => kit::pill(ui, "已暂停", MUTED),
                                Some(i) if i.online => {
                                    kit::pill(ui, "在线", GOOD);
                                    kit::pill(ui, &format!("{} 个会话", i.sessions.len()), if i.sessions.is_empty() { MUTED } else { ACCENT });
                                }
                                Some(_) => kit::pill(ui, "连不上", BAD),
                                None => kit::pill(ui, "检查中", MUTED),
                            }
                        });
                        if proxy {
                            ui.label(RichText::new(format!("SSH 代理 · 只读 · {host}")).size(13.0).color(MUTED));
                        } else if managed {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("SSH · 局域网优先").size(12.0).color(MUTED));
                                let actions: &[(&str, &str)] = if r.paused {
                                    &[("恢复连接", "resume")]
                                } else {
                                    &[("重连", "reconnect"), ("暂停", "pause")]
                                };
                                for &(label, op) in actions {
                                    if kit::btn_ghost(ui, label).clicked() {
                                        self.spawn(vec!["remote".into(), "tunnel".into(), name.clone(), op.into()], vec![], label);
                                        self.last_remote = None;
                                    }
                                }
                            });
                        } else {
                            ui.label(mono(format!("{host}:{port}"), 12.0).color(DIM));
                        }
                        if let Some(i) = &info {
                            let text = if r.paused {
                                "恢复后将自动选择线路".to_owned()
                            } else if i.online || managed {
                                i.hello.trim_start_matches("Error: ").trim_start_matches(&format!("{name}: ")).to_string()
                            } else {
                                "连接失败，请检查网络、转发端口和远端服务".to_string()
                            };
                            ui.add(egui::Label::new(RichText::new(text).size(12.5).color(if i.online { MUTED } else { WARN })).truncate());
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if kit::btn_danger(ui, "删除").clicked() {
                            remove = Some(name.clone());
                        }
                        if proxy && kit::btn_ghost(ui, "查看证据").clicked() {
                            self.ev_source = Some(name.clone());
                            self.dir_sel = None;
                            self.go(Tab::Evidence);
                        }
                        if !proxy && kit::btn_ghost(ui, "连接设置").clicked() {
                            let t = &r.tunnel;
                            let field = |route: &str, key: &str| t[route][key].as_str().unwrap_or_default().to_owned();
                            self.tunnel_edit = Some((name.clone(), [
                                field("lan","config"), field("lan","alias"),
                                field("wan","config"), field("wan","alias"),
                                t["port"].as_u64().unwrap_or(7799).to_string(),
                            ]));
                        }
                    });
                });
                if let Some((device, fields)) = &mut self.tunnel_edit && *device == name {
                    ui.separator();
                    ui.label("两个 SSH 别名须指向同一台电脑。请使用可信配置文件的绝对路径，先核对主机指纹。");
                    for (label, value) in ["局域网配置路径","局域网主机别名","公网配置路径","公网主机别名","远端 AIB 端口"].iter().zip(fields.iter_mut()) {
                        ui.horizontal(|ui| {
                            ui.add_sized([115.,24.], egui::Label::new(*label));
                            ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY));
                        });
                    }
                    let mut args = vec!["remote".into(), "tunnel".into(), name.clone()];
                    let mut close = false;
                    ui.horizontal(|ui| {
                        if kit::btn(ui, "保存并连接").clicked() {
                            args.extend(fields.iter().map(|v| v.trim().to_owned()));
                        }
                        if managed && kit::btn_ghost(ui, "恢复原地址").clicked() {
                            args.push("off".into());
                        }
                        close = kit::btn_ghost(ui, "取消").clicked();
                    });
                    if close || args.len() > 3 { self.tunnel_edit = None; }
                    if args.len() > 3 {
                        self.spawn(args, vec![], "更新 SSH 连接");
                        self.last_remote = None;
                    }
                }
            });
        }
        if let Some(n) = remove {
            self.spawn(vec!["remote".into(), "remove".into(), n.clone()], vec![], &format!("删除 {n}"));
            self.last_remote = None;
        }
        kit::card(ui, |ui| {
            ui.collapsing("添加 SSH 只读代理", |ui| {
                ui.label("使用远端 Windows 上已配对的 AIB 查看会话、证据和记忆。请先核对 SSH 主机指纹。");
                for (label, field) in ["本机设备名", "可信 SSH 配置文件绝对路径", "SSH 主机别名", "云端已配对的设备名", "云端 aib.exe 绝对路径", "云端客户端 AIB_HOME"].iter().zip(&mut self.proxy_fields) {
                    ui.add(egui::TextEdit::singleline(field).hint_text(*label).desired_width(f32::INFINITY));
                }
                if self.proxy_fields.iter().all(|s| !s.trim().is_empty()) && kit::btn_primary(ui, "验证并添加").clicked() {
                    let mut args = vec!["remote".into(), "proxy".into()];
                    args.extend(self.proxy_fields.iter().map(|s| s.trim().to_owned()));
                    self.spawn(args, vec![], "添加 SSH 只读代理");
                }
            });
        });
        let mut trusted_pair = None;
        kit::card(ui, |ui| {
            ui.add_enabled_ui(!self.scanning, |ui| {
                if kit::btn_primary(ui, if self.scanning { "正在扫描…" } else { "扫描局域网电脑" }).clicked() {
                    if let Some(exe) = self.exe() {
                        self.scanning = true;
                        self.scan = None;
                        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
                        std::thread::spawn(move || {
                            let (ok, out) = run::aib(&exe, &["remote", "discover", "--json"], &[]);
                            let result = if ok {
                                serde_json::from_str(&out).map_err(|_| "无法读取扫描结果，请检查 AIB CLI 版本".to_string())
                            } else { Err(out) };
                            let _ = tx.send(Msg::Scan(result));
                            ctx.request_repaint();
                        });
                    } else { self.say("找不到 aib.exe"); }
                }
            });
            match &self.scan {
                Some(Err(e)) => { ui.colored_label(BAD, e); }
                Some(Ok(rows)) if rows.is_empty() => { ui.label("未发现电脑。请确认对方已启动 AIB 服务。"); }
                Some(Ok(rows)) => for device in rows {
                    if self.remotes.iter().any(|r| r.device_id.as_ref() == Some(&device.id)
                        || device.addresses.iter().any(|a| a.to_string() == format!("{}:{}", r.host, r.port))) {
                        continue;
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(&device.name);
                        if self.trusted_ids.contains(&device.id) {
                            if let Some(addr) = device.addresses.first() { ui.label(mono(addr.to_string(), 12.0)); }
                            ui.add_enabled_ui(self.working == 0, |ui| {
                                if kit::btn_primary(ui, "一键配对").clicked() {
                                    let mut name: String = device.name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(28).collect();
                                    if name.is_empty() || self.remotes.iter().any(|r| r.name == name) { name = format!("pc-{}", device.id.chars().take(8).collect::<String>()); }
                                    trusted_pair = Some((name, device.id.clone()));
                                }
                            });
                        } else {
                            for addr in &device.addresses {
                                if kit::btn_ghost(ui, &format!("配对 {addr}")).clicked() {
                                    let alias: String = device.name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(28).collect();
                                    self.r_name = if alias.is_empty() || self.remotes.iter().any(|r| r.name == alias) {
                                        format!("pc-{}", device.id.chars().take(8).collect::<String>())
                                    } else { alias };
                                    self.r_addr = addr.to_string();
                                    self.r_token.clear();
                                    self.selected = Some(device.id.clone());
                                }
                            }
                        }
                    });
                },
                None => {}
            }
        });
        if let Some((name, id)) = trusted_pair {
            self.spawn(vec!["remote".into(), "pair-trusted".into(), name.clone(), id], vec![], &format!("配对 {name}"));
        }
        // add one
        let mut add = false;
        kit::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(bold(if self.selected.is_some() { "输入远端令牌完成配对" } else { "手动添加电脑" }, 15.5));
                if self.selected.is_some() && kit::btn_ghost(ui, "取消选择").clicked() {
                    self.selected = None;
                    self.r_token.clear();
                }
            });
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.r_name).hint_text("名称").desired_width(110.0).margin(Margin::symmetric(8, 6)));
                ui.add_enabled(self.selected.is_none(), egui::TextEdit::singleline(&mut self.r_addr).hint_text("192.168.1.20:7799").desired_width(190.0).margin(Margin::symmetric(8, 6)).font(egui::TextStyle::Monospace));
                ui.add(egui::TextEdit::singleline(&mut self.r_token).password(true).hint_text("令牌").desired_width((ui.available_width() - 90.0).max(120.0)).margin(Margin::symmetric(8, 6)).font(egui::TextStyle::Monospace));
                let ready = self.working == 0 && !self.r_name.trim().is_empty() && !self.r_addr.trim().is_empty() && !self.r_token.trim().is_empty();
                ui.add_enabled_ui(ready, |ui| {
                    if kit::btn_primary(ui, if self.selected.is_some() { "确认配对" } else { "添加" }).clicked() {
                        add = true;
                    }
                });
            });
        });
        if add {
            let mut args = vec!["remote".into(), "pair".into(), self.r_name.trim().to_string(), self.r_addr.trim().to_string(), self.r_token.trim().to_string()];
            if let Some(id) = &self.selected { args.push(id.clone()); }
            self.spawn(args, vec![], &format!("配对 {}", self.r_name.trim()));
            self.r_token.clear();
            self.last_remote = None;
        }

        // this computer as a server
        kit::caption(ui, "让这台电脑被控制");
        let info = files::server_info();
        let mut serve_args: Option<(Vec<String>, &'static str)> = None;
        let mut copy_line: Option<String> = None;
        kit::card(ui, |ui| {
            ui.horizontal(|ui| {
                kit::status_dot(ui, if self.server_up { GOOD } else { DIM }, self.server_up);
                ui.label(bold(if self.server_up { "服务正在运行" } else { "服务没有运行" }, 16.5));
                if let Some(i) = &info {
                    kit::pill(ui, &format!("只允许 {}", if i.allow == "private" { "内网" } else { i.allow.as_str() }), if i.allow == "any" { BAD } else { MUTED });
                }
            });
            ui.label(RichText::new("别的电脑用令牌连进来，控制这台电脑上的浏览器会话。连接没有加密，只在可信的内网里用，或走 SSH 隧道、Tailscale。").size(13.0).color(MUTED));
            if let Some(i) = &info {
                let port = i.listen.rsplit_once(':').map(|x| x.1).unwrap_or("7799");
                let addr = files::lan_address().map(|ip| format!("{ip}:{port}")).unwrap_or_else(|| format!("<这台电脑的地址>:{port}"));
                ui.horizontal(|ui| {
                    ui.label(RichText::new("令牌").color(MUTED));
                    let shown = if self.show_token { i.token.clone() } else { "•".repeat(16) };
                    ui.label(mono(shown, 13.0).color(TEXT));
                    if kit::btn_ghost(ui, if self.show_token { "隐藏" } else { "显示" }).clicked() {
                        self.show_token = !self.show_token;
                    }
                });
                let line = format!("aib remote add {} {addr} {}", "pc1", i.token);
                ui.label(RichText::new("在要控制这台电脑的那台电脑上运行：").size(13.0).color(MUTED));
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(mono(if self.show_token { line.clone() } else { format!("aib remote add pc1 {addr} ••••") }, 12.5).color(Color32::from_rgb(201, 214, 228))).truncate());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        kit::copy_button(ui, &line, &mut self.copied);
                    });
                });
                copy_line = Some(line);
            }
            ui.horizontal(|ui| {
                if !self.server_up && kit::btn_primary(ui, "启动服务").clicked() {
                    serve_args = Some((vec!["serve".into()], "start"));
                }
                if kit::btn(ui, "开机自动启动").on_hover_text("登录 Windows 后在后台自动运行服务").clicked() {
                    serve_args = Some((vec!["serve".into(), "--install".into()], "install"));
                }
                if kit::btn_ghost(ui, "取消自动启动").clicked() {
                    serve_args = Some((vec!["serve".into(), "--uninstall".into()], "uninstall"));
                }
                if info.is_some() && kit::btn_ghost(ui, "换新令牌").on_hover_text("旧令牌立即失效；运行中的服务要重启才会用新令牌").clicked() {
                    serve_args = Some((vec!["serve".into(), "--regen-token".into(), "--show".into()], "token"));
                }
            });
        });
        let _ = copy_line;
        if let Some((args, what)) = serve_args {
            match (what, self.exe()) {
                ("start", Some(exe)) => {
                    let a: Vec<&str> = args.iter().map(String::as_str).collect();
                    let _ = run::start_detached(&exe, &a);
                    self.say("服务已启动（后台运行）。关闭它：任务管理器里结束 aib.exe。");
                    self.last_remote = None;
                }
                _ => {
                    self.spawn(args, vec![], match what { "install" => "设为开机自启", "uninstall" => "取消开机自启", _ => "换新令牌" });
                    self.last_remote = None;
                }
            }
        }
    }

    fn memory_tab(&mut self, ui: &mut egui::Ui) {
        kit::page_title(ui, "记忆", "AI 用 remember/recall 在各个站点下记住的定位器和经验笔记，按电脑分开显示，互不相混。");
        ui.horizontal(|ui| {
            if kit::btn_ghost(ui, "刷新").clicked() {
                self.load_memory();
            }
            if kit::btn_ghost(ui, "打开文件夹").clicked() {
                run::reveal(&files::memory_dir());
            }
        });
        ui.add_space(6.0);

        kit::caption(ui, "这台电脑");
        if self.mem_local.is_empty() {
            kit::card(ui, |ui| {
                ui.label(RichText::new(if self.mem_asked { "还没有记住任何站点" } else { "读取中…" }).color(MUTED));
            });
        } else {
            for h in &self.mem_local {
                memory_host_card(ui, h);
            }
        }

        for r in self.remotes.clone() {
            kit::caption(ui, &format!("{}（远程）", r.name));
            match self.mem_remote.get(&r.name) {
                None => {
                    kit::card(ui, |ui| {
                        ui.label(RichText::new("读取中…").color(MUTED));
                    });
                }
                Some(Err(e)) => {
                    kit::card(ui, |ui| {
                        ui.colored_label(BAD, e);
                    });
                }
                Some(Ok(hosts)) if hosts.is_empty() => {
                    kit::card(ui, |ui| {
                        ui.label(RichText::new("那台电脑上还没有记住任何站点").color(MUTED));
                    });
                }
                Some(Ok(hosts)) => {
                    for h in hosts {
                        memory_host_card(ui, h);
                    }
                }
            }
        }
    }

    fn audit_tab(&mut self, ui: &mut egui::Ui) {
        const PAGE_SIZE: usize = 25;
        kit::page_title(ui, "审计", "这台电脑发给别的电脑的每条指令：发给谁、是什么、成功与否、开始和结束时间、返回了什么。只是这台电脑自己的记录，不是对方的证据（证据留在对方那台电脑上）。");

        let mut new_filter: Option<Option<String>> = None;
        let mut reload = false;
        ui.horizontal(|ui| {
            let mut names: Vec<String> = self.remotes.iter().map(|r| r.name.clone()).collect();
            for e in &self.audit_all {
                if !names.contains(&e.remote) {
                    names.push(e.remote.clone());
                }
            }
            names.sort();
            egui::ComboBox::from_id_salt("auditmachine")
                .width(170.0)
                .selected_text(self.audit_filter.clone().unwrap_or_else(|| "全部电脑".into()))
                .show_ui(ui, |ui| {
                    if ui.selectable_label(self.audit_filter.is_none(), "全部电脑").clicked() {
                        new_filter = Some(None);
                    }
                    for n in names {
                        if ui.selectable_label(self.audit_filter.as_deref() == Some(n.as_str()), &n).clicked() {
                            new_filter = Some(Some(n));
                        }
                    }
                });
            if kit::btn_ghost(ui, "刷新").clicked() {
                reload = true;
            }
            if kit::btn_ghost(ui, "打开文件").clicked() {
                run::reveal(&files::audit_file());
            }
        });
        if let Some(f) = new_filter {
            self.audit_filter = f;
            reload = true;
        }
        if reload {
            self.load_audit();
        }
        ui.add_space(6.0);

        if self.audit_all.is_empty() {
            kit::card(ui, |ui| {
                ui.label(RichText::new("还没有发给别的电脑的指令").color(MUTED));
            });
            return;
        }

        let total = self.audit_all.len();
        let pages = total.div_ceil(PAGE_SIZE).max(1);
        if self.audit_page >= pages {
            self.audit_page = pages - 1;
        }
        let start = self.audit_page * PAGE_SIZE;
        let end = (start + PAGE_SIZE).min(total);
        let detail = self.audit_sel.and_then(|i| self.audit_all.get(i)).cloned();

        let gap = ui.spacing().item_spacing.x;
        let total_w = ui.available_width();
        let left_w = (total_w * 0.42).clamp(320.0, 460.0);
        let right_w = (total_w - left_w - gap - 2.0).max(300.0);
        let h = (ui.available_height() - 4.0).max(300.0);

        let mut picked: Option<usize> = None;
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(left_w, h), egui::Layout::top_down(egui::Align::Min), |ui| {
                egui::ScrollArea::vertical().id_salt("auditlist").max_height(h - 34.0).auto_shrink([false, false]).show(ui, |ui| {
                    for (i, e) in self.audit_all[start..end].iter().enumerate() {
                        audit_row(ui, start + i, e, self.audit_sel == Some(start + i), &mut picked);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("第 {}/{} 页 · 共 {total} 条", self.audit_page + 1, pages)).size(12.5).color(MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(self.audit_page + 1 < pages, |ui| {
                            if kit::btn_ghost(ui, "下一页").clicked() {
                                self.audit_page += 1;
                                self.audit_sel = None;
                            }
                        });
                        ui.add_enabled_ui(self.audit_page > 0, |ui| {
                            if kit::btn_ghost(ui, "上一页").clicked() {
                                self.audit_page -= 1;
                                self.audit_sel = None;
                            }
                        });
                    });
                });
            });
            ui.allocate_ui_with_layout(vec2(right_w, h), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_max_width(right_w);
                match &detail {
                    None => {
                        kit::card(ui, |ui| {
                            ui.label(RichText::new("选一条看详细指令、完整参数和返回内容").color(MUTED));
                        });
                    }
                    Some(e) => audit_detail(ui, e, h),
                }
            });
        });
        if let Some(i) = picked {
            self.audit_sel = Some(i);
        }
    }

    fn evidence_tab(&mut self, ui: &mut egui::Ui) {
        kit::page_title(ui, "证据", if self.ev_source.is_some() { "操作记录保存在远端，选中步骤后下载截图并缓存在本机。" } else { "开启证据记录后，可在此查看本机的操作步骤和截图。" });
        let mut pick_dir: Option<usize> = None;
        let mut pick_step: Option<usize> = None;
        let mut reload = false;
        let mut new_source: Option<Option<String>> = None;
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("evsrc")
                .width(170.0)
                .selected_text(self.ev_source.clone().unwrap_or_else(|| "这台电脑".into()))
                .show_ui(ui, |ui| {
                    if ui.selectable_label(self.ev_source.is_none(), "这台电脑").clicked() {
                        new_source = Some(None);
                    }
                    for r in &self.remotes {
                        if ui.selectable_label(self.ev_source.as_deref() == Some(r.name.as_str()), &r.name).clicked() {
                            new_source = Some(Some(r.name.clone()));
                        }
                    }
                });
            let label = |d: &EvDir| format!("{}  ·  {} 步", files::ago(d.started), d.steps);
            egui::ComboBox::from_id_salt("runs")
                .width(230.0)
                .selected_text(self.dir_sel.and_then(|i| self.dirs.get(i)).map(label).unwrap_or_else(|| "（没有记录）".into()))
                .show_ui(ui, |ui| {
                    for (i, d) in self.dirs.iter().enumerate() {
                        if ui.selectable_label(self.dir_sel == Some(i), label(d)).clicked() {
                            pick_dir = Some(i);
                        }
                    }
                });
            if kit::btn(ui, "刷新").clicked() {
                reload = true;
            }
            if self.ev_source.is_none() && kit::btn(ui, "打开文件夹").clicked() {
                let p = self.dir_sel.and_then(|i| self.dirs.get(i)).map(|d| d.path.clone()).unwrap_or_else(files::evidence_root);
                run::reveal(&p);
            }
        });
        if let Some(src) = new_source {
            self.ev_source = src;
            self.dir_sel = None;
            reload = true;
        }
        if reload {
            self.load_evidence();
        }
        if self.ev_loading {
            ui.horizontal(|ui| { ui.spinner(); ui.label("正在读取远程证据…"); });
            return;
        }
        if self.dirs.is_empty() {
            kit::card(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(14.0);
                    ui.label(bold("还没有记录", 17.0));
                    ui.label(RichText::new(if self.ev_source.is_some() { "那台电脑上还没有记录，或者连不上它。" } else { "AI 用 aib 操作页面之后，这里会出现每一步的截图。" }).color(MUTED));
                    ui.add_space(14.0);
                });
            });
            return;
        }
        let detail = self.step_sel.and_then(|i| self.steps.get(i)).map(|s| (s.n, s.tool.clone(), s.url.clone(), s.args.clone(), s.shot.clone(), s.ok, s.ms));
        let picture = detail.as_ref().and_then(|d| d.4.clone()).and_then(|p| self.texture(&p).map(|t| (p, t)));
        let gap = ui.spacing().item_spacing.x;
        let total = ui.available_width();
        let left_w = 270.0f32.min(total * 0.36);
        let right_w = (total - left_w - gap - 2.0).max(240.0);
        let h = (ui.available_height() - 4.0).max(200.0);
        ui.horizontal_top(|ui| {
            // the steps, newest first
            ui.allocate_ui_with_layout(vec2(left_w, h), egui::Layout::top_down(egui::Align::Min), |ui| {
                egui::Frame::new().fill(CARD).stroke(Stroke::new(1.0, BORDER)).corner_radius(12.0).inner_margin(Margin::symmetric(10, 10)).show(ui, |ui| {
                    ui.set_width(left_w - 22.0);
                    ui.set_height(h - 22.0);
                    egui::ScrollArea::vertical().id_salt("steps").auto_shrink([false, false]).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for (i, s) in self.steps.iter().enumerate().rev() {
                            if kit::step_row(ui, self.step_sel == Some(i), s.ok, s.n, &s.tool, s.ms).clicked() {
                                pick_step = Some(i);
                            }
                        }
                    });
                });
            });
            // the chosen step
            ui.allocate_ui_with_layout(vec2(right_w, h), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_max_width(right_w);
                match &detail {
                    None => {
                        kit::card(ui, |ui| {
                            ui.label(RichText::new("选一步看截图").color(MUTED));
                        });
                    }
                    Some((n, tool, url, args, shot, ok, ms)) => {
                        ui.horizontal(|ui| {
                            ui.label(bold(format!("第 {n} 步"), 18.0));
                            kit::pill(ui, tool, ACCENT);
                            kit::pill(ui, if *ok { "成功" } else { "失败" }, if *ok { GOOD } else { BAD });
                            ui.label(mono(format!("{ms} ms"), 12.0).color(DIM));
                        });
                        if !args.is_empty() {
                            ui.add(egui::Label::new(mono(args, 12.0).color(MUTED)).truncate());
                        }
                        let left = ui.available_height() - 8.0;
                        kit::browser_frame(ui, url, |ui| {
                            egui::ScrollArea::vertical().id_salt("shot").max_height((left - 60.0).max(120.0)).auto_shrink([false, true]).show(ui, |ui| match (shot, &picture) {
                                (Some(p), Some((_, t))) => {
                                    let w = ui.available_width();
                                    let r = t.resolution_vec2();
                                    ui.add(egui::Image::new((t.id(), vec2(w, w * r.y / r.x))).corner_radius(6.0));
                                    if kit::btn_ghost(ui, "用图片查看器打开").clicked() {
                                        run::open_file(p);
                                    }
                                }
                                (Some(p), None) if self.pending_shots.contains(p) => {
                                    ui.spinner();
                                    ui.label("正在下载截图…");
                                }
                                (Some(_), None) => {
                                    ui.label(RichText::new("（图片读不出来）").color(MUTED));
                                }
                                _ => {
                                    ui.label(RichText::new("这一步没有截图").color(MUTED));
                                }
                            });
                        });
                    }
                }
            });
        });
        if let Some(i) = pick_dir {
            self.dir_sel = Some(i);
            self.load_steps();
        }
        if let Some(i) = pick_step {
            self.step_sel = Some(i);
        }
    }

    fn logs_tab(&mut self, ui: &mut egui::Ui) {
        kit::page_title(ui, "日志", "命令行会话的后台进程日志，会话起不来时先看它。");
        let mut changed = false;
        ui.horizontal(|ui| {
            let name = |p: &PathBuf| files::log_label(p);
            egui::ComboBox::from_id_salt("log")
                .width(280.0)
                .selected_text(self.log_sel.and_then(|i| self.logs.get(i)).map(name).unwrap_or_else(|| "（没有日志）".into()))
                .show_ui(ui, |ui| {
                    for (i, p) in self.logs.iter().enumerate() {
                        if ui.selectable_value(&mut self.log_sel, Some(i), name(p)).clicked() {
                            changed = true;
                        }
                    }
                });
            if kit::btn(ui, "刷新").clicked() {
                self.logs = files::logs();
                changed = true;
            }
            if kit::btn(ui, "打开文件夹").clicked() {
                run::reveal(&files::daemon_dir());
            }
        });
        if changed {
            self.log_text = self.log_sel.and_then(|i| self.logs.get(i)).map(|p| files::tail(p, 300)).unwrap_or_default();
        }
        let title = self.log_sel.and_then(|i| self.logs.get(i)).and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let h = (ui.available_height() - 70.0).max(160.0);
        kit::browser_frame(ui, &title, |ui| {
            egui::ScrollArea::both().id_salt("logtext").max_height(h).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                if self.log_text.trim().is_empty() {
                    ui.label(mono("（空）", 13.0).color(DIM));
                } else {
                    ui.add(egui::Label::new(mono(&self.log_text, 12.5).color(Color32::from_rgb(180, 196, 214))).selectable(true));
                }
            });
        });
    }
}

fn step_head(ui: &mut egui::Ui, n: u32, title: &str, sub: &str) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(26.0, 26.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 13.0, ACCENT.gamma_multiply(0.18));
        ui.painter().circle_stroke(rect.center(), 13.0, Stroke::new(1.0, ACCENT.gamma_multiply(0.5)));
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, n.to_string(), egui::FontId::new(13.5, bold_family()), ACCENT);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(bold(title, 17.0));
            ui.label(RichText::new(sub).size(13.0).color(MUTED));
        });
    });
}

fn memory_host_card(ui: &mut egui::Ui, h: &files::MemHost) {
    kit::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(mono(&h.host, 15.5).color(ACCENT));
            kit::pill(ui, &format!("{} 条", h.entries.len()), MUTED);
        });
        for (i, e) in h.entries.iter().enumerate() {
            if i > 0 {
                ui.separator();
            }
            ui.horizontal(|ui| {
                ui.label(bold(&e.name, 14.5));
                if e.locator {
                    kit::pill(ui, "有定位器", ACCENT2);
                }
                if e.misses > 0 {
                    kit::pill(ui, &format!("连续 {} 次没找到", e.misses), WARN);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(files::ago(e.saved_at)).size(12.0).color(DIM));
                });
            });
            if let Some(n) = &e.note {
                ui.label(RichText::new(n).size(13.0).color(MUTED));
            }
        }
    });
}

fn audit_row(ui: &mut egui::Ui, idx: usize, e: &files::AuditEntry, selected: bool, picked: &mut Option<usize>) {
    kit::card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.horizontal(|ui| {
            kit::status_dot(ui, if e.ok { GOOD } else { BAD }, false);
            ui.label(bold(&e.remote, 14.5));
            ui.label(mono(e.tool.as_deref().unwrap_or(&e.op), 12.5).color(ACCENT));
        });
        ui.horizontal(|ui| {
            kit::pill(ui, if e.ok { "成功" } else { "失败" }, if e.ok { GOOD } else { BAD });
            // a fixed-size label for the relative time, so "刚刚" and "3 分钟前" do not push the
            // ms column by a different amount on every row
            ui.add_sized(vec2(64.0, 18.0), egui::Label::new(RichText::new(files::ago(e.started / 1000)).size(12.0).color(DIM)));
            ui.label(mono(format!("{} ms", e.ms()), 11.5).color(DIM));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if kit::btn_ghost(ui, "详情").clicked() {
                    *picked = Some(idx);
                }
            });
        });
        if selected {
            ui.label(RichText::new("已选中，详情见右侧").size(11.0).color(ACCENT));
        }
    });
}

fn audit_detail(ui: &mut egui::Ui, e: &files::AuditEntry, h: f32) {
    egui::Frame::new().fill(CARD).stroke(Stroke::new(1.0, BORDER)).corner_radius(12.0).inner_margin(Margin::symmetric(14, 14)).show(ui, |ui| {
        ui.set_height(h - 28.0);
        egui::ScrollArea::vertical().id_salt("auditdetail").auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(bold(&e.remote, 17.0));
                ui.label(mono(e.tool.as_deref().unwrap_or(&e.op), 14.0).color(ACCENT));
                kit::pill(ui, if e.ok { "成功" } else { "失败" }, if e.ok { GOOD } else { BAD });
            });
            ui.add_space(4.0);
            ui.label(mono(format!("开始  {}", files::when(e.started)), 12.5).color(MUTED));
            ui.label(mono(format!("结束  {}  ({} ms)", files::when(e.ended), e.ms()), 12.5).color(MUTED));
            if let Some(err) = &e.error {
                ui.add_space(6.0);
                ui.label(bold("错误", 13.5).color(BAD));
                ui.add(egui::Label::new(RichText::new(err).color(WARN)).wrap());
            }
            if let Some(args) = &e.args {
                ui.add_space(6.0);
                ui.label(bold("参数", 13.5));
                let text = serde_json::to_string_pretty(args).unwrap_or_default();
                ui.add(egui::Label::new(mono(&text, 12.0).color(Color32::from_rgb(180, 196, 214))).selectable(true));
            }
            if let Some(resp) = &e.response {
                ui.add_space(6.0);
                ui.label(bold("返回内容", 13.5));
                ui.add(egui::Label::new(mono(resp, 12.0).color(Color32::from_rgb(180, 196, 214))).selectable(true));
            }
        });
    });
}

pub(crate) fn option_row(ui: &mut egui::Ui, title: &str, why: &str, flag: &mut bool) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width(ui.available_width() - 70.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(bold(title, 15.5));
            ui.label(RichText::new(why).size(13.0).color(MUTED));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            kit::toggle(ui, flag);
        });
    });
}
