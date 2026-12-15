//! One card per plugin. Only the CLI reads and mutates registry state.
use crate::{kit, run, theme::*};
use eframe::egui::{self, Ui};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::mpsc::{self, Receiver},
};

type Args = Vec<String>;
type Reply = (Args, bool, String);
#[derive(Default)]
pub struct Panel {
    versions: Vec<Value>,
    site: String,
    bindings: BTreeMap<String, String>,
    path: String,
    verified: Option<String>,
    pending: Option<Receiver<Reply>>,
    detail: Option<(Args, Value)>,
    notice: Option<(bool, String)>,
}
fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn key(v: &Value) -> String {
    format!("{}@{}", field(v, "id"), field(v, "version"))
}
fn groups(rows: &[Value]) -> BTreeMap<&str, Vec<&Value>> {
    let mut map = BTreeMap::<_, Vec<_>>::new();
    for v in rows.iter().rev() {
        map.entry(field(v, "id")).or_default().push(v);
    }
    for list in map.values_mut() {
        list.sort_by_key(|v| (v["enabled"] != true, v["installed"] != true));
    }
    map
}
fn label(s: &str) -> &str {
    match s {
        "selection.read" => "读取选项",
        "selection.append" => "追加选择",
        "records.read" => "读取页面记录",
        "multi-select" => "多选框",
        "cascader" => "级联选择器",
        "table" => "表格",
        "button" => "按钮",
        "link" => "链接",
        "candidate" => "登记候选版本",
        "test" => "验证",
        "install" => "安装",
        "bind" => "绑定站点",
        "enable" => "启用",
        "disable" => "停用",
        "rollback" => "回滚",
        "pin" => "锁定",
        "unpin" => "解锁",
        "remote.receipt" => "远程回执",
        "run.start" => "开始执行",
        "run.end" => "执行结束",
        "run.review" => "待复核",
        "grant" => "任务授权",
        "inspect" => "权限与用途",
        "audit" => "运行审计",
        "report" => "验证报告",
        "diff" => "版本比较",
        _ => s,
    }
}
fn tags(v: &Value) -> String {
    let names = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(label)
        .collect::<Vec<_>>()
        .join("  ·  ");
    if names.is_empty() {
        "无".into()
    } else {
        names
    }
}
fn row(ui: &mut Ui, title: &str, text: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(MUTED, title);
        ui.label(text);
    });
}
fn overview(ui: &mut Ui, v: &Value) {
    ui.label(field(v, "description"));
    row(ui, "适用任务", &tags(&v["activation"]["tasks"]));
    row(ui, "支持组件", &tags(&v["activation"]["components"]));
    row(ui, "申请权限", &tags(&v["permissions"]));
}
fn age(ms: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let s = now.saturating_sub(ms / 1000);
    match s {
        0..60 => "刚刚".into(),
        60..3600 => format!("{} 分钟前", s / 60),
        3600..86400 => format!("{} 小时前", s / 3600),
        _ => format!("{} 天前", s / 86400),
    }
}
fn detail(ui: &mut Ui, args: &Args, v: &Value) {
    let op = args[0].as_str();
    if op != "inspect" {
        kit::caption(ui, &format!("{}   {}", label(op), args[1]));
    }
    match op {
        "inspect" => overview(ui, v),
        "diff" => {
            row(
                ui,
                "版本",
                &format!(
                    "{}  →  {}    ·    {} 行差异",
                    args[2],
                    args[3],
                    v["changes"].as_array().map_or(0, Vec::len)
                ),
            );
            for (name, path) in [
                ("权限", "/permissions"),
                ("组件", "/activation/components"),
                ("任务", "/activation/tasks"),
                ("依赖", "/requires"),
            ] {
                let a = v["before"].pointer(path).unwrap_or(&Value::Null);
                let b = v["after"].pointer(path).unwrap_or(&Value::Null);
                row(
                    ui,
                    name,
                    &if a == b {
                        "无变化".into()
                    } else {
                        format!("{} → {}", tags(a), tags(b))
                    },
                );
            }
            ui.collapsing("代码差异", |ui| {
                for line in v["changes"].as_array().into_iter().flatten() {
                    for (k, sign, color) in [("before", "−", BAD), ("after", "+", GOOD)] {
                        if let Some(t) = line[k].as_str() {
                            ui.colored_label(
                                color,
                                kit::mono(format!("{} {sign} {t}", line["line"]), 12.),
                            );
                        }
                    }
                }
            });
        }
        _ => {
            let rows = v.as_array().map(Vec::as_slice).unwrap_or_default();
            if rows.is_empty() {
                ui.colored_label(MUTED, "暂无记录");
            }
            for e in rows.iter().rev().take(10) {
                let d = &e["detail"];
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(MUTED, age(e["time_ms"].as_u64().unwrap_or_default()));
                    ui.label(label(field(e, "op")));
                    if let Some(pass) = d["pass"].as_bool() {
                        if pass {
                            ui.colored_label(GOOD, "通过");
                        } else {
                            ui.colored_label(BAD, "未通过");
                        }
                    }
                    for k in ["suite", "reason", "error", "task", "version"] {
                        if let Some(t) = d[k].as_str().filter(|s| !s.is_empty()) {
                            ui.colored_label(MUTED, t);
                        }
                    }
                    if let Some(n) = d["summary"]["added"].as_u64() {
                        ui.label(format!("已追加 {n} 项"));
                    }
                });
            }
            if rows.len() > 10 {
                ui.colored_label(MUTED, format!("最近 10 条，共 {} 条", rows.len()));
            }
        }
    }
    ui.collapsing("技术详情 · JSON", |ui| {
        ui.monospace(serde_json::to_string_pretty(v).unwrap_or_default());
    });
}
fn history(ui: &mut Ui, versions: &[&Value], next: &mut Option<Args>) {
    let main = versions[0];
    let id = field(main, "id");
    let current = field(main, "version");
    let active = main["enabled"] == true;
    ui.collapsing(
        format!("版本历史   ·   {} 个版本", versions.len()),
        |ui| {
            for &v in versions {
                let k = key(v);
                let installed = v["installed"] == true;
                let version = field(v, "version");
                ui.push_id(&k, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(kit::bold(format!("v{version}"), 14.));
                        let state = if v["enabled"] == true {
                            "当前使用"
                        } else if !installed {
                            "未安装"
                        } else if active {
                            "备用版本"
                        } else {
                            "未启用"
                        };
                        ui.colored_label(MUTED, state)
                            .on_hover_text(field(v, "digest"));
                        for op in ["inspect", "report", "audit"] {
                            if kit::btn_ghost(ui, label(op)).clicked() {
                                *next = Some(vec![op.into(), k.clone()]);
                            }
                        }
                        if version == current {
                            return;
                        }
                        if active && kit::btn(ui, "比较").clicked() {
                            *next = Some(vec![
                                "diff".into(),
                                id.into(),
                                current.into(),
                                version.into(),
                            ]);
                        }
                        if !installed || main["pinned"] == true {
                            return;
                        }
                        if active && main["parent"] == v["digest"] {
                            if kit::btn(ui, "回滚到此版").clicked() {
                                *next = Some(vec![
                                    "rollback".into(),
                                    id.into(),
                                    "--to".into(),
                                    version.into(),
                                ]);
                            }
                        } else if kit::btn(ui, if active { "切换到此版" } else { "启用" }).clicked()
                        {
                            *next = Some(vec!["enable".into(), k.clone()]);
                        }
                    })
                });
            }
        },
    );
}
impl Panel {
    pub fn refresh(&mut self, exe: Option<PathBuf>, ctx: &egui::Context) {
        self.start(exe, ctx, vec!["list".into()]);
    }
    fn start(&mut self, exe: Option<PathBuf>, ctx: &egui::Context, args: Args) {
        if self.pending.is_some() {
            return;
        }
        let Some(exe) = exe else {
            self.notice = Some((false, "请先配置 AIB 可执行文件".into()));
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut cmd = vec!["plugin"];
            cmd.extend(args.iter().map(String::as_str));
            if args[0] == "list" {
                cmd.push("--all");
            }
            let (ok, out) = run::aib(&exe, &cmd, &[]);
            let _ = tx.send((args, ok, out));
            ctx.request_repaint();
        });
    }
    fn receive(&mut self, (args, ok, out): Reply) -> Option<Args> {
        let op = args[0].as_str();
        if op == "test" {
            self.verified = None;
        }
        if !ok {
            self.notice = Some((false, out));
            return None;
        }
        let data = serde_json::from_str::<Value>(&out).unwrap_or(Value::Null);
        match op {
            "list" => {
                self.versions = data.as_array().cloned().unwrap_or_default();
                self.detail = None;
                if !self.versions.iter().any(|v| field(v, "site") == self.site) {
                    self.site = self
                        .versions
                        .first()
                        .map(|v| field(v, "site").to_owned())
                        .unwrap_or_default();
                }
                let first = *groups(&self.versions)
                    .values()
                    .find(|g| field(g[0], "site") == self.site)?
                    .first()?;
                return Some(vec!["inspect".into(), key(first)]);
            }
            "bind" => {
                self.site = field(&data, "site").to_owned();
                self.bindings.remove(&args[1]);
                self.notice = Some((true, "已绑定到此站点，所有版本共用。".into()));
                return Some(vec!["list".into()]);
            }
            "inspect" | "audit" | "report" | "diff" => self.detail = Some((args, data)),
            "test" => {
                if data["pass"] == true {
                    self.verified = data["digest"].as_str().map(String::from);
                }
                self.notice = Some(if self.verified.is_some() {
                    (true, "验证通过，可以安装此版本".into())
                } else {
                    (false, format!("验证未通过  {}", field(&data, "error")))
                });
                return Some(vec!["list".into()]);
            }
            _ => {
                if op == "install" {
                    self.verified = None;
                }
                self.notice = Some((true, format!("{}成功", label(op))));
                return Some(vec!["list".into()]);
            }
        }
        None
    }
    pub fn show(&mut self, ui: &mut Ui, exe: Option<PathBuf>) {
        if let Some(reply) = self.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.pending = None;
            if let Some(args) = self.receive(reply) {
                self.start(exe.clone(), ui.ctx(), args);
            }
        }
        let mut next = None;
        let all = groups(&self.versions);
        let mut sites = BTreeMap::<&str, usize>::new();
        for versions in all.values() {
            *sites.entry(field(versions[0], "site")).or_default() += 1;
        }
        kit::page_title(
            ui,
            "插件",
            "按站点管理本机插件。只有当前网页与绑定站点一致时，助手才能发现和使用插件。",
        );
        ui.add_enabled_ui(self.pending.is_none(), |ui| {
            if !sites.is_empty() {
                kit::caption(ui, "所属站点");
                ui.horizontal_wrapped(|ui| {
                    for (site, count) in sites {
                        let title = if site.is_empty() { "未绑定" } else { site };
                        let text = format!("{title}  ·  {count}");
                        let response = if self.site == site {
                            kit::btn_primary(ui, &text)
                        } else {
                            kit::btn(ui, &text)
                        };
                        if response.clicked() && self.site != site {
                            self.site = site.into();
                            self.detail = None;
                            self.notice = None;
                            next = all
                                .values()
                                .find(|g| field(g[0], "site") == site)
                                .map(|g| vec!["inspect".into(), key(g[0])]);
                        }
                    }
                });
                ui.add_space(10.);
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.path)
                            .desired_width(270.)
                            .hint_text("可信插件目录的绝对路径"),
                    )
                    .changed()
                {
                    self.verified = None;
                    self.notice = None;
                }
                if kit::btn(ui, "验证").clicked() && !self.path.is_empty() {
                    next = Some(vec!["test".into(), self.path.clone()]);
                }
                if let Some(hash) = &self.verified
                    && kit::btn_primary(ui, "安装").clicked()
                {
                    next = Some(vec![
                        "install".into(),
                        self.path.clone(),
                        "--digest".into(),
                        hash.clone(),
                    ]);
                }
                if kit::btn_ghost(ui, "刷新").clicked() {
                    next = Some(vec!["list".into()]);
                }
                if self.pending.is_some() {
                    ui.spinner();
                }
            });
            if let Some((ok, msg)) = &self.notice {
                ui.colored_label(if *ok { GOOD } else { BAD }, msg);
            }
            if all.is_empty() && self.pending.is_none() {
                ui.label("暂无插件。请先验证可信目录，安装后再启用。");
            }
            for (id, versions) in all {
                let v = versions[0];
                if field(v, "site") != self.site {
                    continue;
                }
                let active = v["enabled"] == true;
                let pinned = v["pinned"] == true;
                let current = key(v);
                let selected = self.detail.as_ref().filter(|(a, _)| {
                    a[1] == id || a[1].split_once('@').is_some_and(|(name, _)| name == id)
                });
                ui.add_space(12.);
                ui.push_id(id, |ui| {
                    kit::card(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(kit::bold(id, 19.));
                            ui.colored_label(MUTED, format!("v{}", field(v, "version")));
                            if self.site.is_empty() {
                                kit::pill(ui, "未绑定 · 不可用", WARN);
                            } else if active {
                                kit::pill(ui, "已启用", GOOD);
                            } else if v["installed"] == true {
                                kit::pill(ui, "未启用", MUTED);
                            } else {
                                kit::pill(ui, "待安装", WARN);
                            }
                            if pinned {
                                kit::pill(ui, "已锁定", WARN);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if active {
                                        if kit::btn(ui, "停用").clicked() {
                                            next = Some(vec!["disable".into(), current.clone()]);
                                        }
                                        if kit::btn_ghost(
                                            ui,
                                            if pinned { "解锁" } else { "锁定版本" },
                                        )
                                        .clicked()
                                        {
                                            next = Some(vec![
                                                if pinned { "unpin" } else { "pin" }.into(),
                                                current.clone(),
                                            ]);
                                        }
                                    } else if v["installed"] == true
                                        && kit::btn_primary(ui, "启用").clicked()
                                    {
                                        next = Some(vec!["enable".into(), current.clone()]);
                                    }
                                },
                            );
                        });
                        if self.site.is_empty() {
                            ui.add_space(8.);
                            ui.colored_label(
                                MUTED,
                                "绑定后升级与回滚都沿用此站点。其他站点请使用独立插件 ID。",
                            );
                            ui.horizontal_wrapped(|ui| {
                                let input = self.bindings.entry(id.to_string()).or_default();
                                ui.add(
                                    egui::TextEdit::singleline(input)
                                        .desired_width(300.)
                                        .hint_text("https://example.com"),
                                );
                                if kit::btn(ui, "绑定站点").clicked() && !input.trim().is_empty()
                                {
                                    next = Some(vec![
                                        "bind".into(),
                                        id.into(),
                                        "--site".into(),
                                        input.trim().into(),
                                    ]);
                                }
                            });
                        }
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            for action in ["inspect", "report", "audit"] {
                                let on = selected
                                    .is_some_and(|(a, _)| a[0] == action && a[1] == current);
                                if ui.selectable_label(on, label(action)).clicked() {
                                    next = Some(vec![action.into(), current.clone()]);
                                }
                            }
                        });
                        if let Some((args, data)) = selected {
                            if args[0] == "inspect" && args[1] != current {
                                kit::caption(ui, &format!("正在查看  {}", args[1]));
                            }
                            ui.push_id(args, |ui| detail(ui, args, data));
                        }
                        ui.separator();
                        history(ui, &versions, &mut next);
                    })
                });
            }
        });
        if let Some(args) = next {
            self.notice = None;
            self.start(exe, ui.ctx(), args);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn one_card_prefers_enabled_even_after_rollback() {
        let rows = [
            json!({"id":"a","version":"1","installed":true,"enabled":true}),
            json!({"id":"a","version":"2","installed":true}),
            json!({"id":"b","version":"1","installed":true}),
            json!({"id":"b","version":"2"}),
        ];
        let g = groups(&rows);
        assert_eq!(g.len(), 2);
        assert_eq!(g["a"].len(), 2);
        assert_eq!(key(g["a"][0]), "a@1");
        assert_eq!(key(g["b"][0]), "b@1");
    }
    #[test]
    fn site_filter_keeps_inspection_in_scope() {
        let mut panel = Panel {
            site: "https://b.test".into(),
            ..Default::default()
        };
        let rows = serde_json::json!([
            {"id":"a","version":"1","site":"https://a.test"},
            {"id":"b","version":"2","site":"https://b.test"}]);
        let action = panel
            .receive((vec!["list".into()], true, rows.to_string()))
            .unwrap();
        assert_eq!(action[1], "b@2");
    }
    #[test]
    fn failed_verification_revokes_install() {
        let mut p = Panel::default();
        p.receive((
            vec!["test".into()],
            true,
            r#"{"pass":true,"digest":"abc"}"#.into(),
        ));
        assert!(p.verified.is_some());
        assert!(
            p.receive((vec!["test".into()], false, "bad".into()))
                .is_none()
        );
        assert!(p.verified.is_none());
    }
    #[test]
    fn permissions_keep_unknown_values() {
        assert_eq!(
            tags(&json!(["selection.read", "custom"])),
            "读取选项  ·  custom"
        );
    }
}
