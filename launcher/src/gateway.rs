use crate::{kit, run, theme::*};
use eframe::egui::{self, Ui};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver},
};

#[derive(Default)]
pub struct Panel {
    snapshot: Value,
    task: Option<Receiver<(String, bool, String)>>,
    notice: String,
    confirm: Option<String>,
    selected: Option<String>,
    legacy: bool,
    origin: String,
    label: String,
    code: String,
}

impl Panel {
    fn launch(&mut self, ctx: &egui::Context, exe: Option<PathBuf>, args: Vec<String>) {
        let Some(exe) = exe else {
            self.notice = "找不到 AIB 主程序".into();
            return;
        };
        if self.task.is_some() {
            return;
        }
        let code = if args[0] == "join" {
            std::mem::take(&mut self.code)
        } else {
            String::new()
        };
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        self.task = Some(rx);
        std::thread::spawn(move || {
            let cmd: Vec<_> = std::iter::once("gateway")
                .chain(args.iter().map(String::as_str))
                .collect();
            if args[0] == "pair" {
                let (ok, code) = run::aib(&exe, &["gateway", "code", &args[1]], &[]);
                if !ok {
                    let _ = tx.send(("pair".into(), false, code));
                    ctx.request_repaint();
                    return;
                }
                let _ = tx.send(("code".into(), true, code));
                ctx.request_repaint();
            }
            let (ok, text) = if args[0] == "join" {
                run::enroll(&exe, &cmd, &code)
            } else {
                run::aib(&exe, &cmd, &[])
            };
            let _ = tx.send((args[0].clone(), ok, text));
            ctx.request_repaint();
        });
    }
    pub fn refresh(&mut self, exe: Option<PathBuf>, ctx: &egui::Context) {
        self.launch(ctx, exe, vec!["list".into()]);
    }
    pub fn show(&mut self, ui: &mut Ui, exe: Option<PathBuf>) -> bool {
        if let Some((op, ok, text)) = self.task.as_ref().and_then(|r| r.try_recv().ok()) {
            if op == "code" {
                self.notice = format!("请在节点核对 {text}，一致后在该电脑输入本地确认码。");
                ui.ctx().request_repaint();
            } else {
                self.task = None;
                if !ok {
                    self.notice =
                        format!("未完成 · {}", text.chars().take(180).collect::<String>());
                } else if op == "list" || op == "scan" {
                    if let Ok(v) = serde_json::from_str::<Value>(&text) {
                        self.snapshot = v;
                        if op == "scan"
                            && self.snapshot["candidates"]
                                .as_object()
                                .is_none_or(|v| v.is_empty())
                        {
                            self.notice = "未发现新的轻量节点".into();
                        }
                    } else {
                        self.notice = "请检查 AIB 主程序版本".into();
                    }
                } else {
                    self.notice = match op.as_str() {
                        "pair" => "配对成功，节点仅限本地使用".into(),
                        "pause" => "已暂停此网关对节点的访问".into(),
                        "resume" => "已恢复".into(),
                        "revoke" => "已解除配对".into(),
                        "open" => "测试页已就绪".into(),
                        "close" => "已关闭测试页".into(),
                        _ => text.chars().take(512).collect(),
                    };
                    self.refresh(exe.clone(), ui.ctx());
                }
            }
        }
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.legacy, false, "局域网节点");
            ui.selectable_value(&mut self.legacy, true, "原有直连");
        });
        ui.add_space(12.);
        if self.legacy {
            return true;
        }
        let mut next = None;
        ui.add_enabled_ui(self.task.is_none(), |ui| {
            kit::card(ui, |ui| {
                ui.horizontal(|ui| {
                    let watching = self.snapshot["watching"] == true;
                    kit::pill(
                        ui,
                        if watching {
                            "后台运行中"
                        } else {
                            "本地网关"
                        },
                        ACCENT,
                    );
                    if kit::btn_ghost(
                        ui,
                        if watching {
                            "停止后台连接"
                        } else {
                            "启用后台连接"
                        },
                    )
                    .clicked()
                    {
                        next = Some(vec![if watching { "stop" } else { "start" }.into()]);
                    }
                    if kit::btn_primary(ui, "扫描轻量节点").clicked() {
                        next = Some(vec!["scan".into()]);
                    }
                    if kit::btn_ghost(ui, "刷新").clicked() {
                        next = Some(vec!["list".into()]);
                    }
                });
                kit::caption(ui, "首次配对需在节点电脑确认。当前仅支持内置测试页。");
            });
            let joined = self.snapshot["hub"].is_object();
            kit::card(ui, |ui| {
                if joined {
                    let hub = &self.snapshot["hub"];
                    ui.horizontal_wrapped(|ui| {
                        ui.label(kit::bold(hub["space"].as_str().unwrap_or("Hub"), 17.));
                        if hub["connected"] == true {
                            kit::pill(ui, "Hub 已连接", GOOD)
                        } else if self.snapshot["watching"] == true {
                            kit::pill(ui, "等待连接", WARN)
                        } else {
                            kit::pill(ui, "已停止", MUTED)
                        }
                        ui.label(hub["origin"].as_str().unwrap_or_default());
                    });
                    ui.horizontal_wrapped(|ui| {
                        let shared = self.snapshot["host_shared"] == true;
                        if kit::btn(
                            ui,
                            if shared {
                                "取消共享本机"
                            } else {
                                "共享本机"
                            },
                        )
                        .clicked()
                        {
                            next = Some(vec![
                                if shared { "unshare-host" } else { "share-host" }.into(),
                            ]);
                        }
                        if kit::btn_ghost(ui, "退出 Hub").clicked() {
                            self.confirm = Some("leave".into())
                        }
                    });
                    if self.confirm.as_deref() == Some("leave") {
                        ui.horizontal_wrapped(|ui| {
                            ui.label("停止共享并删除本机注册凭证？");
                            if kit::btn_danger(ui, "确认退出").clicked() {
                                next = Some(vec!["leave".into()]);
                                self.confirm = None;
                            }
                            if kit::btn(ui, "取消").clicked() {
                                self.confirm = None;
                            }
                        });
                    }
                } else {
                    ui.collapsing("加入 AIB Hub", |ui| {
                        kit::caption(ui, "加入后开启后台连接。仅上报你主动共享的设备。");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.origin)
                                .hint_text("https://hub.example.com"),
                        );
                        ui.add(egui::TextEdit::singleline(&mut self.label).hint_text("网关名称"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.code)
                                .password(true)
                                .hint_text("一次性注册码"),
                        );
                        if kit::btn_primary(ui, "加入工作区").clicked() {
                            next = Some(vec![
                                "join".into(),
                                self.origin.trim().to_string(),
                                self.label.trim().to_string(),
                            ]);
                        }
                    });
                }
            });
            ui.add_space(10.);
            if let Some(nodes) = self.snapshot["nodes"].as_array() {
                ui.add_space(12.);
                kit::caption(ui, &format!("已配对 · {}", nodes.len()));
                for item in nodes {
                    let row = &item["node"];
                    let id = row["id"].as_str().unwrap_or_default();
                    let paused = row["paused"] == true;
                    let online = item["online"] == true;
                    kit::card(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(kit::bold(row["name"].as_str().unwrap_or("Node"), 17.));
                            if paused {
                                kit::pill(ui, "已暂停", WARN)
                            } else if online {
                                kit::pill(ui, "在线", GOOD)
                            } else {
                                kit::pill(ui, "离线", MUTED)
                            }
                            ui.label(
                                kit::mono(row["address"].as_str().unwrap_or(""), 12.).color(DIM),
                            );
                        });
                        ui.horizontal_wrapped(|ui| {
                            if online && kit::btn(ui, "选择节点").clicked() {
                                self.selected = Some(id.into())
                            }
                            if kit::btn_ghost(ui, if paused { "恢复" } else { "暂停" }).clicked()
                            {
                                next = Some(vec![
                                    if paused { "resume" } else { "pause" }.into(),
                                    id.into(),
                                ]);
                            }
                            if joined {
                                let shared = row["shared"] == true;
                                if kit::btn_ghost(
                                    ui,
                                    if shared {
                                        "取消共享"
                                    } else {
                                        "共享至 Hub"
                                    },
                                )
                                .clicked()
                                {
                                    next = Some(vec![
                                        if shared { "unshare" } else { "share" }.into(),
                                        id.into(),
                                    ]);
                                }
                            }
                            if kit::btn_ghost(ui, "解除配对").clicked() {
                                self.confirm = Some(id.into())
                            }
                        });
                        if self.confirm.as_deref() == Some(id) {
                            ui.label("解除后将关闭此节点的测试会话，重新连接需再次确认。");
                            ui.horizontal(|ui| {
                                if kit::btn_danger(ui, "确认解除").clicked() {
                                    next = Some(vec!["revoke".into(), id.into()]);
                                    self.confirm = None;
                                }
                                if kit::btn(ui, "取消").clicked() {
                                    self.confirm = None;
                                }
                            });
                        }
                        if online && self.selected.as_deref() == Some(id) {
                            ui.horizontal_wrapped(|ui| {
                                for (label, op) in [
                                    ("打开测试页", "open"),
                                    ("读取页面", "read"),
                                    ("关闭会话", "close"),
                                ] {
                                    if kit::btn(ui, label).clicked() {
                                        next = Some(vec![op.into(), id.into()]);
                                    }
                                }
                            });
                        }
                    });
                }
            }
            if let Some(found) = self.snapshot["candidates"].as_object() {
                for (id, row) in found {
                    if let (Some(addr), Some(name)) =
                        (row["addresses"][0].as_str(), row["name"].as_str())
                    {
                        kit::card(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(kit::bold(name, 17.));
                                ui.label(addr);
                                if kit::btn(ui, "申请配对").clicked() {
                                    next = Some(vec![
                                        "pair".into(),
                                        id.clone(),
                                        addr.into(),
                                        name.into(),
                                    ]);
                                }
                            });
                        });
                    }
                }
            }
        });
        if self.task.is_some() {
            ui.spinner();
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(300));
        }
        if !self.notice.is_empty() {
            ui.label(&self.notice);
        }
        if let Some(args) = next {
            self.notice.clear();
            self.launch(ui.ctx(), exe, args)
        }
        false
    }
}
