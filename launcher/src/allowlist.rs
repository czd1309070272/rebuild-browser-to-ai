use crate::{
    domains::{self, Policy},
    files::local_root,
    kit,
    theme::*,
};
use eframe::egui;

pub struct Editor {
    policy: Policy,
    input: String,
    error: Option<String>,
}

impl Editor {
    pub fn load() -> Self {
        let (policy, error) = match Policy::read(&local_root()) {
            Ok(p) => (p, None),
            Err(e) => (
                Policy {
                    enabled: true,
                    domains: vec![],
                },
                Some(format!(
                    "白名单读取失败，已阻止访问。重新设置将覆盖损坏的配置。{e}"
                )),
            ),
        };
        Self {
            policy,
            error,
            input: String::new(),
        }
    }

    fn save(&mut self, next: Policy) {
        match next.save(&local_root()) {
            Ok(()) => {
                self.policy = next;
                self.input.clear();
                self.error = None;
            }
            Err(e) => self.error = Some(format!("设置未保存。{e}")),
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        kit::caption(ui, "网页访问");
        kit::card(ui, |ui| {
            let mut next = self.policy.clone();
            crate::app::option_row(
                ui,
                "域名白名单",
                "开启后仅允许访问下列域名。关闭后可自由访问，已添加的域名会保留。",
                &mut next.enabled,
            );
            if next.enabled != self.policy.enabled {
                self.save(next);
            }
            if self.policy.enabled {
                ui.separator();
                if self.policy.domains.is_empty() {
                    ui.colored_label(BAD, "白名单为空，浏览器无法启动，已有会话也无法访问网页。");
                }
                ui.horizontal(|ui| {
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.input)
                            .hint_text("输入域名或粘贴完整网址")
                            .desired_width((ui.available_width() - 90.).max(100.)),
                    );
                    if kit::btn_primary(ui, "添加").clicked()
                        || (field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    {
                        match domains::normalize(&self.input) {
                            Ok(host) if self.policy.domains.contains(&host) => {
                                self.error = Some("此域名已添加".into())
                            }
                            Ok(host) => {
                                let mut next = self.policy.clone();
                                next.domains.push(host);
                                next.domains.sort();
                                self.save(next);
                            }
                            Err(e) => self.error = Some(e.to_string()),
                        }
                    }
                });
                ui.colored_label(
                    MUTED,
                    "网址只保留域名，同域页面可自由跳转。*.example.com 仅匹配子域名。",
                );
                let mut remove = None;
                for (i, host) in self.policy.domains.iter().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(host);
                        if kit::btn_ghost(ui, "移除").clicked() {
                            remove = Some(i);
                        }
                    });
                }
                if let Some(i) = remove {
                    let mut next = self.policy.clone();
                    next.domains.remove(i);
                    self.save(next);
                }
            }
            if let Some(error) = &self.error {
                ui.colored_label(BAD, error);
            }
            ui.colored_label(
                MUTED,
                "仅限制网页导航，不限制图片和接口请求。远程任务在执行电脑上设置。",
            );
        });
    }
}
