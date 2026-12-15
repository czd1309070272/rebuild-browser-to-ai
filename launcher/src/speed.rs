use crate::{kit, pace_config, theme::*};
use eframe::egui;

pub struct Speed {
    active: Option<u32>,
    error: Option<String>,
}

impl Speed {
    pub fn load() -> Self {
        let result = pace_config::read(&crate::files::local_root());
        let active = result.as_ref().ok().copied();
        Self {
            active,
            error: result
                .err()
                .map(|e| format!("无法读取限速，请重新选择档位。{e}")),
        }
    }

    fn apply(&mut self, rate: u32) {
        match pace_config::save(&crate::files::local_root(), rate) {
            Ok(()) => {
                self.active = Some(rate);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("设置未保存。{e}")),
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        kit::caption(ui, "操作速度");
        kit::card(ui, |ui| {
            let presets = [(5, "保守"), (10, "标准"), (20, "快速"), (0, "极速")];
            if let Some(active) = self.active
                && !presets.iter().any(|&(rate, _)| rate == active)
            {
                ui.colored_label(MUTED, "正在沿用旧版设置，选择档位后生效。");
            }
            ui.horizontal_wrapped(|ui| {
                for (rate, name) in presets {
                    let button = if self.active == Some(rate) {
                        kit::btn_primary(ui, name)
                    } else {
                        kit::btn(ui, name)
                    };
                    if button.clicked() {
                        self.apply(rate);
                    }
                }
            });
            if let Some(error) = &self.error {
                ui.colored_label(BAD, error);
            }
            ui.colored_label(MUTED, "本机所有会话共用。远程任务按执行电脑的档位运行。");
        });
    }
}
