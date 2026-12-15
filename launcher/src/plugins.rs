//! Local plugin management. The CLI is the only writer of registry state.
use crate::{kit, run, theme::*};
use eframe::egui;
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver},
};

#[derive(Default)]
pub struct Panel {
    versions: Vec<Value>,
    path: String,
    verified: Option<(String, String)>,
    pending: Option<Receiver<(String, bool, String)>>,
    detail: String,
    error: bool,
}

impl Panel {
    pub fn refresh(&mut self, exe: Option<PathBuf>, ctx: &egui::Context) {
        self.start(exe, ctx, vec!["list".into()]);
    }
    fn start(&mut self, exe: Option<PathBuf>, ctx: &egui::Context, args: Vec<String>) {
        if self.pending.is_some() {
            return;
        }
        let Some(exe) = exe else {
            self.error = true;
            self.detail = "请先配置 AIB 可执行文件".into();
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut cmd = vec!["plugin"];
            cmd.extend(args.iter().map(String::as_str));
            let (ok, out) = run::aib(&exe, &cmd, &[]);
            let _ = tx.send((args[0].clone(), ok, out));
            ctx.request_repaint();
        });
    }

    pub fn show(&mut self, ui: &mut egui::Ui, exe: Option<PathBuf>) {
        kit::page_title(
            ui,
            "插件",
            "本机版本与验证记录。只测试可信目录中的代码，安装后需要单独启用。",
        );
        if let Some((op, ok, out)) = self.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.pending = None;
            self.error = !ok;
            let parsed = serde_json::from_str::<Value>(&out).ok();
            if ok && op == "list" {
                self.versions = parsed
                    .and_then(|v| v.as_array().cloned())
                    .unwrap_or_default();
            } else {
                if op == "test" {
                    self.verified = parsed
                        .as_ref()
                        .and_then(|v| v["digest"].as_str())
                        .map(|h| (self.path.clone(), h.into()));
                }
                self.detail = parsed
                    .map(|v| serde_json::to_string_pretty(&v).unwrap_or_default())
                    .unwrap_or(out);
                self.refresh(exe.clone(), ui.ctx());
            }
        }
        let mut next = None;
        if self.pending.is_some() {
            ui.spinner();
        }
        ui.add_enabled_ui(self.pending.is_none(), |ui| {
            kit::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.path)
                                .hint_text("插件目录绝对路径"),
                        )
                        .changed()
                    {
                        self.verified = None;
                    }
                    if kit::btn(ui, "验证").clicked() && !self.path.is_empty() {
                        next = Some(vec!["test".into(), self.path.clone()]);
                    }
                    if let Some((path, hash)) = &self.verified {
                        if kit::btn_primary(ui, "安装已验证版本").clicked() {
                            next = Some(vec![
                                "install".into(),
                                path.clone(),
                                "--digest".into(),
                                hash.clone(),
                            ]);
                        }
                    }
                    if kit::btn_ghost(ui, "刷新").clicked() {
                        next = Some(vec!["list".into()]);
                    }
                });
            });
            if self.versions.is_empty() {
                ui.label("暂无版本记录");
            }
            for v in self.versions.iter().rev() {
                let id = v["id"].as_str().unwrap_or_default();
                let version = v["version"].as_str().unwrap_or_default();
                let key = format!("{id}@{version}");
                let active = v["enabled"] == true;
                let installed = v["installed"] == true;
                let pinned = v["pinned"] == true;
                ui.add_space(10.);
                ui.push_id(&key, |ui| {
                    kit::card(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(kit::bold(&key, 16.));
                            let label = if pinned {
                                "已锁定"
                            } else if active {
                                "已启用"
                            } else if installed {
                                "已安装"
                            } else {
                                "未安装"
                            };
                            kit::pill(ui, label, if active { GOOD } else { ACCENT });
                            ui.label(kit::mono(
                                v["digest"]
                                    .as_str()
                                    .unwrap_or("")
                                    .chars()
                                    .take(12)
                                    .collect::<String>(),
                                12.,
                            ));
                        });
                        ui.horizontal_wrapped(|ui| {
                            let mut actions = vec![
                                ("权限", "inspect"),
                                ("验证报告", "report"),
                                ("版本历史", "history"),
                                ("运行审计", "audit"),
                            ];
                            if active {
                                actions.push(if pinned {
                                    ("解锁", "unpin")
                                } else {
                                    ("锁定", "pin")
                                });
                                actions.push(("禁用", "disable"));
                            } else if installed {
                                actions.push(("启用", "enable"));
                            }
                            for (label, action) in actions {
                                if kit::btn(ui, label).clicked() {
                                    next = Some(vec![action.into(), key.clone()]);
                                }
                            }
                            if !active
                                && let Some(current) = self
                                    .versions
                                    .iter()
                                    .find(|x| x["id"] == id && x["enabled"] == true)
                            {
                                if kit::btn(ui, "版本比较").clicked() {
                                    next = Some(vec![
                                        "diff".into(),
                                        id.into(),
                                        current["version"].as_str().unwrap_or_default().into(),
                                        version.into(),
                                    ]);
                                }
                                if installed && kit::btn(ui, "回滚到此版本").clicked() {
                                    next = Some(vec![
                                        "rollback".into(),
                                        id.into(),
                                        "--to".into(),
                                        version.into(),
                                    ]);
                                }
                            }
                        });
                    })
                });
            }
        });
        if let Some(args) = next {
            self.start(exe, ui.ctx(), args);
        }
        if !self.detail.is_empty() {
            ui.add_space(12.);
            ui.label(kit::bold("操作详情", 16.));
            if self.error {
                ui.colored_label(BAD, &self.detail);
            } else {
                ui.monospace(&self.detail);
            }
        }
    }
}
