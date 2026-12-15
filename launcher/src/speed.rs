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
            ui.horizontal_wrapped(|ui| {
                ui.label(kit::bold("本机共享上限", 16.));
                match self.active {
                    Some(0) => kit::pill(ui, "不限速", WARN),
                    Some(v) => kit::pill(ui, &format!("每秒 {v} 次"), GOOD),
                    None => kit::pill(ui, "设置异常", BAD),
                }
            });
            ui.add_space(6.);
            ui.horizontal_wrapped(|ui| {
                for (rate, name) in [
                    (5, "保守 · 5"),
                    (10, "标准 · 10"),
                    (20, "快速 · 20"),
                    (0, "极速"),
                ] {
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
            ui.colored_label(MUTED, "批量选择逐项计数，读取和截图不限速。远程任务按执行电脑的档位运行。");
        });
    }
}
