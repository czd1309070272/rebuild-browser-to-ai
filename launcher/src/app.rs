//! The window.

use crate::config::Config;
use crate::files::{self, EvDir, SkillState, Step};
use crate::run;
use crate::theme::{ACCENT, BAD, GOOD, MUTED, WARN};
use eframe::egui::{self, Color32, RichText};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab {
    Sessions,
    Options,
    Connect,
    Evidence,
    Logs,
}

#[derive(Clone)]
struct Sess {
    name: String,
    pid: String,
    dev: bool,
    pictures: bool,
    watch: Option<String>,
    evidence: Option<bool>,
}

enum Msg {
    Sessions(Vec<Sess>),
    Note(String),
}

pub struct App {
    ctx: egui::Context,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    cfg: Config,
    tab: Tab,
    sessions: Vec<Sess>,
    asked: bool,
    last_refresh: Option<Instant>,
    working: usize,
    note: (String, Instant),
    // connect
    skill_note: String,
    // evidence
    dirs: Vec<EvDir>,
    dir_sel: Option<usize>,
    steps: Vec<Step>,
    step_sel: Option<usize>,
    textures: HashMap<PathBuf, Option<egui::TextureHandle>>,
    evidence_loaded: Option<Instant>,
    // logs
    logs: Vec<PathBuf>,
    log_sel: Option<usize>,
    log_text: String,
    // development aid: AIB_LAUNCHER_SHOT=file.png [AIB_LAUNCHER_TAB=0..4] saves this window's own picture and exits
    shot: Option<(PathBuf, u32)>,
}

impl App {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = channel();
        let mut app = Self {
            ctx,
            tx,
            rx,
            cfg: Config::load(),
            tab: Tab::Sessions,
            sessions: Vec::new(),
            asked: false,
            last_refresh: None,
            working: 0,
            note: (String::new(), Instant::now()),
            skill_note: String::new(),
            dirs: Vec::new(),
            dir_sel: None,
            steps: Vec::new(),
            step_sel: None,
            textures: HashMap::new(),
            evidence_loaded: None,
            logs: Vec::new(),
            log_sel: None,
            log_text: String::new(),
            shot: std::env::var_os("AIB_LAUNCHER_SHOT").map(|p| (PathBuf::from(p), 0)),
        };
        if let Some(t) = std::env::var("AIB_LAUNCHER_TAB").ok().and_then(|v| v.parse::<usize>().ok()) {
            app.tab = [Tab::Sessions, Tab::Options, Tab::Connect, Tab::Evidence, Tab::Logs].get(t).copied().unwrap_or(Tab::Sessions);
            if app.tab == Tab::Evidence {
                app.load_evidence();
            }
        }
        app.refresh();
        app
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
                Msg::Sessions(s) => {
                    self.sessions = s;
                    self.asked = true;
                }
                Msg::Note(n) => {
                    self.working = self.working.saturating_sub(1);
                    self.note = (n, Instant::now());
                }
            }
        }
        // the list follows what happens outside the launcher too
        if self.tab == Tab::Sessions && self.last_refresh.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            self.refresh();
        }
        self.ctx.request_repaint_after(Duration::from_secs(1));
    }

    fn load_evidence(&mut self) {
        self.dirs = files::evidence_dirs();
        self.evidence_loaded = Some(Instant::now());
        if self.dir_sel.is_none_or(|i| i >= self.dirs.len()) {
            self.dir_sel = if self.dirs.is_empty() { None } else { Some(0) };
        }
        self.load_steps();
    }

    fn load_steps(&mut self) {
        self.steps = self.dir_sel.and_then(|i| self.dirs.get(i)).map(|d| files::steps(&d.path)).unwrap_or_default();
        self.step_sel = if self.steps.is_empty() { None } else { Some(self.steps.len() - 1) };
    }

    fn texture(&mut self, path: &PathBuf) -> Option<egui::TextureHandle> {
        if !self.textures.contains_key(path) {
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
}

fn read_sessions(exe: &std::path::Path) -> Vec<Sess> {
    let (_, out) = run::aib(exe, &["status"], &[]);
    out.lines()
        .filter_map(|l| {
            let (name, rest) = l.split_once(": running (")?;
            let rest = rest.trim_end_matches(')');
            let parts: Vec<&str> = rest.split(", ").collect();
            Some(Sess {
                name: name.to_string(),
                pid: parts.first().map(|p| p.trim_start_matches("pid ").to_string()).unwrap_or_default(),
                dev: parts.contains(&"development mode"),
                pictures: parts.contains(&"pictures on"),
                watch: parts.iter().find_map(|p| p.strip_prefix("watch ").map(str::to_string)),
                evidence: parts.iter().find_map(|p| match *p {
                    "evidence on" => Some(true),
                    "evidence off" => Some(false),
                    _ => None,
                }),
            })
        })
        .collect()
}

fn tag(ui: &mut egui::Ui, text: &str, color: Color32) {
    ui.label(RichText::new(text).small().color(color));
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::group(ui.style())
        .fill(Color32::from_rgb(22, 27, 34))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.pump();
        self.take_picture(ui.ctx());
        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("AIB").heading().strong().color(ACCENT));
                ui.label(RichText::new("给 AI 用的浏览器").color(MUTED));
                ui.add_space(18.0);
                for (t, label) in [(Tab::Sessions, "会话"), (Tab::Options, "选项"), (Tab::Connect, "接入"), (Tab::Evidence, "证据"), (Tab::Logs, "日志")] {
                    if ui.selectable_label(self.tab == t, RichText::new(label).size(16.0)).clicked() {
                        self.tab = t;
                        if t == Tab::Evidence {
                            self.load_evidence();
                        }
                        if t == Tab::Logs {
                            self.logs = files::logs();
                            self.log_sel = if self.logs.is_empty() { None } else { Some(0) };
                            self.log_text = self.log_sel.map(|i| files::tail(&self.logs[i], 300)).unwrap_or_default();
                        }
                    }
                }
            });
            ui.add_space(6.0);
        });
        egui::Panel::bottom("bottom").show(ui, |ui| {
            ui.horizontal(|ui| {
                if self.working > 0 {
                    ui.spinner();
                }
                let fresh = self.note.1.elapsed() < Duration::from_secs(20);
                ui.label(RichText::new(if fresh { self.note.0.as_str() } else { "" }).color(MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match self.exe() {
                    Some(p) => ui.label(RichText::new(p.display().to_string()).small().color(MUTED)),
                    None => ui.label(RichText::new("找不到 aib.exe").small().color(BAD)),
                });
            });
        });
        egui::CentralPanel::default_margins().show(ui, |ui| match self.tab {
            Tab::Sessions => self.sessions_tab(ui),
            Tab::Options => self.options_tab(ui),
            Tab::Connect => self.connect_tab(ui),
            Tab::Evidence => self.evidence_tab(ui),
            Tab::Logs => self.logs_tab(ui),
        });
    }
}

impl App {
    /// The development aid above: after a moment, ask for a picture of this window and save it.
    fn take_picture(&mut self, ctx: &egui::Context) {
        let Some((path, frames)) = self.shot.as_mut() else { return };
        *frames += 1;
        if *frames == 40 {
            let (path, c2) = (path.clone(), ctx.clone());
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                let [w, h] = img.resolution();
                let _ = image::save_buffer(&path, img.as_raw(), w as u32, h as u32, image::ColorType::Rgba8);
                c2.send_viewport_cmd(egui::ViewportCommand::Close);
            })));
        }
        ctx.request_repaint();
    }

    fn sessions_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("正在运行的会话");
        ui.label(RichText::new("每个会话是一个独立的浏览器。AI 通过 aib 命令或 MCP 使用它们；这里可以看、可以关。").color(MUTED));
        ui.add_space(4.0);
        let mut stop: Option<String> = None;
        let mut evidence: Option<(String, bool)> = None;
        let mut watch: Option<String> = None;
        card(ui, |ui| {
            if self.sessions.is_empty() {
                ui.label(RichText::new(if self.asked { "现在没有会话在运行。" } else { "读取中…" }).color(MUTED));
            }
            for s in &self.sessions {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("●").color(GOOD));
                    ui.label(RichText::new(&s.name).strong().size(16.0));
                    ui.label(RichText::new(format!("pid {}", s.pid)).small().color(MUTED));
                    if s.dev {
                        tag(ui, "开发模式", WARN);
                    }
                    if s.pictures {
                        tag(ui, "截图", ACCENT);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("关闭").clicked() {
                            stop = Some(s.name.clone());
                        }
                        if let Some(on) = s.evidence {
                            if ui.button(if on { "证据：开" } else { "证据：关" }).on_hover_text("每步改变页面后存一张截图和一行日志，点一下切换").clicked() {
                                evidence = Some((s.name.clone(), !on));
                            }
                        }
                        if let Some(w) = &s.watch {
                            if ui.button("观察页").on_hover_text("在浏览器里实时看这个会话在做什么").clicked() {
                                watch = Some(w.clone());
                            }
                        }
                    });
                });
                ui.separator();
            }
        });
        if let Some(n) = stop {
            self.spawn(vec!["stop".into(), "--session".into(), n.clone()], vec![], &format!("关闭 {n}"));
        }
        if let Some((n, on)) = evidence {
            let mode = if on { "on" } else { "off" };
            self.spawn(vec!["evidence".into(), mode.into(), "--session".into(), n.clone()], vec![], &format!("{n} 证据记录 {mode}"));
        }
        if let Some(w) = watch {
            self.ctx.open_url(egui::OpenUrl::new_tab(w));
        }

        ui.add_space(10.0);
        ui.heading("新建会话");
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("名称");
                ui.add(egui::TextEdit::singleline(&mut self.cfg.name).desired_width(140.0));
                ui.label("打开");
                ui.add(egui::TextEdit::singleline(&mut self.cfg.url).desired_width(360.0));
                let name_ok = !self.cfg.name.trim().is_empty() && self.cfg.name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
                ui.add_enabled_ui(name_ok && self.exe().is_some(), |ui| {
                    if ui.button(RichText::new("启动").strong()).clicked() {
                        self.cfg.save();
                        let args = vec!["open".into(), self.cfg.url.trim().to_string(), "--session".into(), self.cfg.name.trim().to_string()];
                        self.spawn(args, self.cfg.env(), &format!("启动 {}", self.cfg.name.trim()));
                    }
                });
                if !name_ok {
                    ui.label(RichText::new("名称只能用字母、数字、. _ -").small().color(BAD));
                }
            });
            ui.label(RichText::new(format!("按“选项”页的设置启动：{}", self.mode_summary())).small().color(MUTED));
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("刷新").clicked() {
                self.refresh();
            }
            ui.add_enabled_ui(!self.sessions.is_empty(), |ui| {
                if ui.button(RichText::new("全部关闭").color(BAD)).on_hover_text("包括别的程序正在用的会话").clicked() {
                    self.spawn(vec!["stop".into(), "--all".into()], vec![], "关闭全部会话");
                }
            });
        });
    }

    fn mode_summary(&self) -> String {
        let mut v = vec![if self.cfg.headed { "可见窗口" } else { "后台无界面" }];
        if self.cfg.dev {
            v.push("开发模式");
        }
        if self.cfg.vision {
            v.push("截图");
        }
        v.push(if self.cfg.temp_profile { "临时配置（不保存登录）" } else { "保存登录的配置" });
        v.push(if self.cfg.evidence { "记录证据" } else { "不记录证据" });
        v.join("，")
    }

    fn options_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("启动选项");
        ui.label(RichText::new("改动对之后新建的会话生效（也用于“接入”页生成的配置）；已经在运行的会话不变。").color(MUTED));
        ui.add_space(4.0);
        let before = self.cfg.clone();
        card(ui, |ui| {
            let c = &mut self.cfg;
            let rows: [(&mut bool, &str, &str); 5] = [
                (&mut c.headed, "可见浏览器窗口", "默认是后台无界面。打开后会话会出现一个真实的浏览器窗口，登录、验证码这类要人来做的步骤更方便。"),
                (&mut c.dev, "开发模式", "给测试自己网站用：console、network、check、evaluate、steps 等命令，用文字、选择器指定元素。别的网站不要开。"),
                (&mut c.vision, "截图模式", "让 AI 能看图：screenshot 和 click-at。AI 本身要能看图才有用。"),
                (&mut c.temp_profile, "临时配置（不保存登录）", "每次用全新的浏览器配置，登录和 cookie 不保留。关掉则用保存下来的配置，登录会保留。"),
                (&mut c.evidence, "记录证据", "每步改变页面的操作之后，在你的电脑上存一张截图和一行日志，AI 看不到。"),
            ];
            for (flag, title, why) in rows {
                ui.checkbox(flag, RichText::new(title).strong());
                ui.label(RichText::new(why).small().color(MUTED));
                ui.add_space(4.0);
            }
            ui.horizontal(|ui| {
                ui.label("会话空闲多久后自动关闭");
                ui.add(egui::DragValue::new(&mut c.idle_min).range(1..=1440).suffix(" 分钟"));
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
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.heading("接入 Claude");
            let exe = self.exe();
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("aib.exe 的位置");
                    let shown = exe.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
                    let mut text = if self.cfg.exe.trim().is_empty() { shown } else { self.cfg.exe.clone() };
                    if ui.add(egui::TextEdit::singleline(&mut text).desired_width(520.0)).changed() {
                        self.cfg.exe = text;
                        self.cfg.save();
                    }
                    if exe.is_some() {
                        ui.label(RichText::new("已找到").color(GOOD));
                    } else {
                        ui.label(RichText::new("没找到").color(BAD));
                    }
                });
            });
            let Some(exe) = exe else {
                return;
            };
            let path = exe.display().to_string().trim_start_matches(r"\\?\").to_string();
            let env = self.cfg.mcp_env();

            ui.add_space(8.0);
            ui.heading("作为 MCP 服务");
            ui.label(RichText::new(format!("配置里带上“选项”页的设置：{}", self.mode_summary())).small().color(MUTED));
            let mut code = format!("claude mcp add --scope user");
            for (k, v) in &env {
                code.push_str(&format!(" --env {k}={v}"));
            }
            code.push_str(&format!(" aib -- \"{path}\" mcp"));
            let mut server = serde_json::json!({"command": path, "args": ["mcp"]});
            if !env.is_empty() {
                server["env"] = serde_json::Value::Object(env.iter().map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone()))).collect());
            }
            let desktop = serde_json::to_string_pretty(&serde_json::json!({"mcpServers": {"aib": server}})).unwrap_or_default();
            snippet(ui, "Claude Code（在终端里运行一次）", &code);
            snippet(ui, "Claude Desktop 或别的 MCP 客户端（放进它的配置文件的 mcpServers 里）", &desktop);

            ui.add_space(8.0);
            ui.heading("让 AI 知道怎么用（skill）");
            ui.label(RichText::new("装进 ~/.claude/skills。里面写了页面文本怎么读、该守哪些规矩（只读、登录交给用户等）；路径会换成这台电脑上的 aib.exe。").small().color(MUTED));
            card(ui, |ui| {
                for s in files::SKILLS.iter() {
                    let state = s.state(Some(&exe));
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(s.name).strong());
                        ui.label(RichText::new(s.what).color(MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (label, color) = match state {
                                SkillState::Missing => ("安装", ACCENT),
                                SkillState::Different => ("更新（会覆盖现有文件）", WARN),
                                SkillState::Current => ("重新安装", MUTED),
                            };
                            if ui.button(RichText::new(label).color(color)).clicked() {
                                self.skill_note = match s.install(Some(&exe)) {
                                    Ok(p) => format!("已写入 {}", p.display()),
                                    Err(e) => format!("写入失败：{e}"),
                                };
                            }
                            ui.label(match state {
                                SkillState::Missing => RichText::new("未安装").color(MUTED),
                                SkillState::Current => RichText::new("已是最新").color(GOOD),
                                SkillState::Different => RichText::new("内容不同").color(WARN),
                            });
                        });
                    });
                }
                if !self.skill_note.is_empty() {
                    ui.label(RichText::new(&self.skill_note).small().color(MUTED));
                }
            });
        });
    }

    fn evidence_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("证据");
            ui.label(RichText::new("AI 每做一步改变页面的操作，aib 在你电脑上存的截图和日志（AI 自己看不到）。").color(MUTED));
        });
        ui.horizontal(|ui| {
            if ui.button("刷新").clicked() {
                self.load_evidence();
            }
            if ui.button("打开文件夹").clicked() {
                let p = self.dir_sel.and_then(|i| self.dirs.get(i)).map(|d| d.path.clone()).unwrap_or_else(files::evidence_root);
                run::reveal(&p);
            }
        });
        if self.dirs.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new("还没有记录。AI 用 aib 操作页面之后，这里会出现。").color(MUTED));
            return;
        }
        let mut pick_dir: Option<usize> = None;
        let mut pick_step: Option<usize> = None;
        // the chosen step: what it was, and its picture
        let detail = self.step_sel.and_then(|i| self.steps.get(i)).map(|s| (s.n, s.tool.clone(), s.url.clone(), s.args.clone(), s.shot.clone()));
        let picture = detail.as_ref().and_then(|d| d.4.clone()).and_then(|p| self.texture(&p).map(|t| (p, t)));
        ui.columns(3, |cols| {
            // runs
            cols[0].label(RichText::new("每次运行").strong());
            egui::ScrollArea::vertical().id_salt("dirs").auto_shrink([false, false]).show(&mut cols[0], |ui| {
                for (i, d) in self.dirs.iter().enumerate() {
                    let label = format!("{}  ·  {} 步", files::ago(d.started), d.steps);
                    if ui.selectable_label(self.dir_sel == Some(i), label).clicked() {
                        pick_dir = Some(i);
                    }
                }
            });
            // steps
            cols[1].label(RichText::new("步骤").strong());
            egui::ScrollArea::vertical().id_salt("steps").auto_shrink([false, false]).show(&mut cols[1], |ui| {
                for (i, s) in self.steps.iter().enumerate().rev() {
                    let text = format!("{:>3}   {}   {} ms{}", s.n, s.tool, s.ms, if s.ok { "" } else { "   失败" });
                    if ui.selectable_label(self.step_sel == Some(i), RichText::new(text).color(if s.ok { Color32::PLACEHOLDER } else { BAD })).clicked() {
                        pick_step = Some(i);
                    }
                }
            });
            // the picture
            let ui = &mut cols[2];
            match &detail {
                None => {
                    ui.label(RichText::new("选一步看截图").color(MUTED));
                }
                Some((n, tool, url, args, shot)) => {
                    ui.label(RichText::new(format!("第 {n} 步：{tool}")).strong());
                    if !args.is_empty() {
                        ui.label(RichText::new(args).small().color(MUTED));
                    }
                    ui.label(RichText::new(url).small().color(MUTED));
                    egui::ScrollArea::vertical().id_salt("shot").auto_shrink([false, false]).show(ui, |ui| match (shot, &picture) {
                        (Some(p), Some((_, t))) => {
                            let w = ui.available_width();
                            let r = t.resolution_vec2();
                            ui.add(egui::Image::new((t.id(), egui::vec2(w, w * r.y / r.x))).corner_radius(4.0));
                            if ui.button("用图片查看器打开").clicked() {
                                run::open_file(p);
                            }
                        }
                        (Some(_), None) => {
                            ui.label(RichText::new("（图片读不出来）").color(MUTED));
                        }
                        _ => {
                            ui.label(RichText::new("这一步没有截图").color(MUTED));
                        }
                    });
                }
            }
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
        ui.heading("日志");
        ui.label(RichText::new("每个命令行会话的后台进程把日志写在这里，会话起不来时先看它。").color(MUTED));
        let mut changed = false;
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("log").width(260.0).selected_text(self.log_sel.and_then(|i| self.logs.get(i)).and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "（没有日志）".into())).show_ui(ui, |ui| {
                for (i, p) in self.logs.iter().enumerate() {
                    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    if ui.selectable_value(&mut self.log_sel, Some(i), name).clicked() {
                        changed = true;
                    }
                }
            });
            if ui.button("刷新").clicked() {
                self.logs = files::logs();
                changed = true;
            }
            if ui.button("打开文件夹").clicked() {
                run::reveal(&files::daemon_dir());
            }
        });
        if changed {
            self.log_text = self.log_sel.and_then(|i| self.logs.get(i)).map(|p| files::tail(p, 300)).unwrap_or_default();
        }
        egui::ScrollArea::both().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(&self.log_text).monospace()).selectable(true));
        });
    }
}

fn snippet(ui: &mut egui::Ui, title: &str, code: &str) {
    ui.add_space(4.0);
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("复制").clicked() {
                    ui.ctx().copy_text(code.to_string());
                }
            });
        });
        ui.add(egui::Label::new(RichText::new(code).monospace().color(Color32::from_rgb(201, 209, 217))).selectable(true).wrap());
    });
}
