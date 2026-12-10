//! Fonts (Chinese text needs a system font) and the look.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Stroke, TextStyle};
use std::sync::Arc;

pub const ACCENT: Color32 = Color32::from_rgb(88, 166, 255);
pub const GOOD: Color32 = Color32::from_rgb(86, 211, 100);
pub const BAD: Color32 = Color32::from_rgb(248, 81, 73);
pub const WARN: Color32 = Color32::from_rgb(227, 179, 65);
pub const MUTED: Color32 = Color32::from_rgb(139, 148, 158);

pub fn apply(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    for p in [
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\msyh.ttf",
        "C:\\Windows\\Fonts\\simhei.ttf",
        "C:\\Windows\\Fonts\\simsun.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/System/Library/Fonts/PingFang.ttc",
    ] {
        if let Ok(bytes) = std::fs::read(p) {
            fonts.font_data.insert("cjk".into(), Arc::new(FontData::from_owned(bytes)));
            for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                if let Some(list) = fonts.families.get_mut(&fam) {
                    list.push("cjk".into());
                }
            }
            break;
        }
    }
    ctx.set_fonts(fonts);

    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::from_rgb(13, 17, 23);
    v.window_fill = Color32::from_rgb(22, 27, 34);
    v.extreme_bg_color = Color32::from_rgb(9, 12, 16);
    v.faint_bg_color = Color32::from_rgb(22, 27, 34);
    v.selection.bg_fill = Color32::from_rgb(31, 78, 140);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT;
    let r = CornerRadius::same(6);
    v.widgets.noninteractive.corner_radius = r;
    v.widgets.inactive.corner_radius = r;
    v.widgets.hovered.corner_radius = r;
    v.widgets.active.corner_radius = r;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(48, 54, 61));
    v.widgets.inactive.bg_fill = Color32::from_rgb(33, 38, 45);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(33, 38, 45);
    v.widgets.hovered.bg_fill = Color32::from_rgb(48, 54, 61);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(48, 54, 61);
    ctx.set_visuals(v);

    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(10.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.text_styles.insert(TextStyle::Body, egui::FontId::proportional(15.0));
        s.text_styles.insert(TextStyle::Button, egui::FontId::proportional(15.0));
        s.text_styles.insert(TextStyle::Heading, egui::FontId::proportional(21.0));
        s.text_styles.insert(TextStyle::Monospace, egui::FontId::monospace(13.5));
        s.text_styles.insert(TextStyle::Small, egui::FontId::proportional(12.5));
    });
}
