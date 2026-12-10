//! Palette, fonts and the base look: a dark, calm "control room" with a sky-blue accent.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Stroke, TextStyle};
use std::sync::Arc;

pub const BG: Color32 = Color32::from_rgb(9, 13, 19);
pub const SIDE: Color32 = Color32::from_rgb(12, 17, 24);
pub const CARD: Color32 = Color32::from_rgb(17, 24, 35);
pub const CARD_HI: Color32 = Color32::from_rgb(22, 32, 46);
pub const INSET: Color32 = Color32::from_rgb(8, 12, 18);
pub const BORDER: Color32 = Color32::from_rgb(31, 41, 55);
pub const TEXT: Color32 = Color32::from_rgb(230, 237, 243);
pub const MUTED: Color32 = Color32::from_rgb(131, 145, 163);
pub const DIM: Color32 = Color32::from_rgb(91, 104, 120);
pub const ACCENT: Color32 = Color32::from_rgb(56, 189, 248);
pub const ACCENT2: Color32 = Color32::from_rgb(167, 139, 250);
pub const GOOD: Color32 = Color32::from_rgb(52, 211, 153);
pub const WARN: Color32 = Color32::from_rgb(251, 191, 36);
pub const BAD: Color32 = Color32::from_rgb(248, 113, 113);

/// Family for headings and emphasis (a semibold face where the system has one).
pub fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

fn load(fonts: &mut FontDefinitions, key: &str, paths: &[&str]) -> bool {
    for p in paths {
        if let Ok(bytes) = std::fs::read(p) {
            fonts.font_data.insert(key.into(), Arc::new(FontData::from_owned(bytes)));
            return true;
        }
    }
    false
}

pub fn apply(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let w = "C:\\Windows\\Fonts\\";
    let latin = load(&mut fonts, "ui", &[&format!("{w}segoeui.ttf")]);
    let latin_bold = load(&mut fonts, "ui-bold", &[&format!("{w}seguisb.ttf"), &format!("{w}segoeuib.ttf")]);
    let mono = load(&mut fonts, "mono", &[&format!("{w}CascadiaMono.ttf"), &format!("{w}CascadiaCode.ttf"), &format!("{w}consola.ttf")]);
    let cjk = load(&mut fonts, "cjk", &[
        &format!("{w}msyh.ttc"), &format!("{w}msyh.ttf"), &format!("{w}simhei.ttf"), &format!("{w}simsun.ttc"),
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", "/System/Library/Fonts/PingFang.ttc",
    ]);
    let cjk_bold = load(&mut fonts, "cjk-bold", &[&format!("{w}msyhbd.ttc"), &format!("{w}msyh.ttc")]);
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    if latin {
        prop.insert(0, "ui".into());
    }
    if cjk {
        prop.push("cjk".into());
    }
    let monof = fonts.families.entry(FontFamily::Monospace).or_default();
    if mono {
        monof.insert(0, "mono".into());
    }
    if cjk {
        monof.push("cjk".into());
    }
    let mut bold: Vec<String> = Vec::new();
    if latin_bold {
        bold.push("ui-bold".into());
    } else if latin {
        bold.push("ui".into());
    }
    if cjk_bold {
        bold.push("cjk-bold".into());
    }
    if bold.is_empty() {
        bold.push("Ubuntu-Light".into());
    }
    fonts.families.insert(bold_family(), bold);
    ctx.set_fonts(fonts);

    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.extreme_bg_color = INSET;
    v.faint_bg_color = CARD;
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(56, 189, 248, 60);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT;
    let r = CornerRadius::same(8);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = r;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.inactive.bg_fill = CARD_HI;
    v.widgets.inactive.weak_bg_fill = CARD_HI;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.hovered.bg_fill = Color32::from_rgb(30, 44, 62);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(30, 44, 62);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(52, 70, 94));
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    v.widgets.active.bg_fill = Color32::from_rgb(38, 56, 80);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(38, 56, 80);
    v.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    ctx.set_visuals(v);

    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(10.0, 10.0);
        s.spacing.button_padding = egui::vec2(14.0, 7.0);
        s.spacing.interact_size.y = 30.0;
        // scroll bars take their own room instead of lying over the content
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        s.spacing.scroll.bar_width = 9.0;
        s.text_styles.insert(TextStyle::Body, egui::FontId::proportional(15.0));
        s.text_styles.insert(TextStyle::Button, egui::FontId::proportional(14.5));
        s.text_styles.insert(TextStyle::Heading, egui::FontId::new(24.0, bold_family()));
        s.text_styles.insert(TextStyle::Monospace, egui::FontId::monospace(13.5));
        s.text_styles.insert(TextStyle::Small, egui::FontId::proportional(12.5));
    });
}
