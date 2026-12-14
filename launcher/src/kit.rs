//! The window's own widgets: cards, pills, buttons, switches, the sidebar, icons.

use crate::theme::*;
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, vec2};
use std::time::{Duration, Instant};

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(bold_family()).size(size)
}

pub fn mono(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).monospace().size(size)
}

/// A page's title and the line under it.
pub fn page_title(ui: &mut Ui, title: &str, sub: &str) {
    ui.add_space(4.0);
    ui.label(bold(title, 26.0));
    if !sub.is_empty() {
        ui.label(RichText::new(sub).color(MUTED));
    }
    ui.add_space(6.0);
}

/// A small caption above a group.
pub fn caption(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).size(12.5).color(DIM).extra_letter_spacing(0.6));
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(12.0)
        .inner_margin(Margin::symmetric(18, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub fn pill(ui: &mut Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.16))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.35)))
        .corner_radius(20.0)
        .inner_margin(Margin::symmetric(9, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).color(color));
        });
}

fn button(ui: &mut Ui, text: &str, fill: Color32, stroke: Color32, color: Color32) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(color))
            .fill(fill)
            .stroke(Stroke::new(1.0, stroke))
            .corner_radius(8.0)
            .min_size(vec2(0.0, 32.0)),
    )
}

pub fn btn(ui: &mut Ui, text: &str) -> egui::Response {
    button(ui, text, CARD_HI, BORDER, TEXT)
}

pub fn btn_primary(ui: &mut Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(Color32::from_rgb(6, 20, 32)).family(bold_family()))
            .fill(ACCENT)
            .stroke(Stroke::NONE)
            .corner_radius(8.0)
            .min_size(vec2(0.0, 32.0)),
    )
}

pub fn btn_danger(ui: &mut Ui, text: &str) -> egui::Response {
    button(ui, text, BAD.gamma_multiply(0.10), BAD.gamma_multiply(0.4), BAD)
}

pub fn btn_ghost(ui: &mut Ui, text: &str) -> egui::Response {
    button(ui, text, Color32::TRANSPARENT, Color32::TRANSPARENT, MUTED)
}

/// An on/off switch.
pub fn toggle(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(42.0, 24.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let off = Color32::from_rgb(40, 52, 68);
    let bg = Color32::from_rgb(
        egui::lerp(off.r() as f32..=ACCENT.r() as f32, t) as u8,
        egui::lerp(off.g() as f32..=ACCENT.g() as f32, t) as u8,
        egui::lerp(off.b() as f32..=ACCENT.b() as f32, t) as u8,
    );
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(12), bg);
    let x = egui::lerp((rect.left() + 12.0)..=(rect.right() - 12.0), t);
    p.circle_filled(Pos2::new(x, rect.center().y), 8.5, if *on { Color32::WHITE } else { Color32::from_rgb(170, 181, 196) });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// A status dot; a live one sends out a slow ring.
pub fn status_dot(ui: &mut Ui, color: Color32, live: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
    let c = rect.center();
    if live {
        let t = ui.ctx().input(|i| i.time) as f32;
        let phase = (t * 0.7).fract();
        ui.painter().circle_filled(c, 4.5 + 6.0 * phase, color.gamma_multiply(0.30 * (1.0 - phase)));
        ui.ctx().request_repaint_after(Duration::from_millis(40));
    }
    ui.painter().circle_filled(c, 4.5, color);
}

pub fn copy_button(ui: &mut Ui, text: &str, copied: &mut Option<(String, Instant)>) {
    let fresh = copied.as_ref().is_some_and(|(t, at)| t == text && at.elapsed() < Duration::from_millis(1600));
    let r = if fresh { button(ui, "已复制", GOOD.gamma_multiply(0.15), GOOD.gamma_multiply(0.4), GOOD) } else { btn(ui, "复制") };
    if r.clicked() {
        ui.ctx().copy_text(text.to_string());
        *copied = Some((text.to_string(), Instant::now()));
    }
    if fresh {
        ui.ctx().request_repaint_after(Duration::from_millis(1700));
    }
}

/// Text meant to be copied: monospace on a dark inset, with an accent bar.
pub fn code_block(ui: &mut Ui, title: &str, code: &str, copied: &mut Option<(String, Instant)>) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).family(bold_family()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| copy_button(ui, code, copied));
        });
        let r = egui::Frame::new()
            .fill(INSET)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(8.0)
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(mono(code, 13.0).color(Color32::from_rgb(201, 214, 228))).selectable(true).wrap());
            });
        let bar = Rect::from_min_size(r.response.rect.left_top() + vec2(0.0, 6.0), vec2(3.0, r.response.rect.height() - 12.0));
        ui.painter().rect_filled(bar, CornerRadius::same(2), ACCENT);
    });
}

/// A page of someone else's browser: window dots, an address bar, then the content.
pub fn browser_frame(ui: &mut Ui, address: &str, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(INSET).stroke(Stroke::new(1.0, BORDER)).corner_radius(12.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(bar, CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 }, CARD);
        for (i, c) in [BAD, WARN, GOOD].iter().enumerate() {
            p.circle_filled(Pos2::new(bar.left() + 18.0 + i as f32 * 16.0, bar.center().y), 5.0, c.gamma_multiply(0.7));
        }
        let url = Rect::from_min_max(Pos2::new(bar.left() + 70.0, bar.top() + 7.0), Pos2::new(bar.right() - 12.0, bar.bottom() - 7.0));
        p.rect_filled(url, CornerRadius::same(7), INSET);
        let shown: String = address.chars().take(90).collect();
        p.with_clip_rect(url.shrink2(vec2(4.0, 0.0))).text(Pos2::new(url.left() + 10.0, url.center().y), Align2::LEFT_CENTER, shown, FontId::monospace(12.0), MUTED);
        egui::Frame::new().inner_margin(Margin::same(8)).show(ui, add);
    });
}

// ---- the sidebar ----

#[derive(Clone, Copy)]
pub enum Icon {
    Sessions,
    Options,
    Connect,
    Evidence,
    Logs,
    Remote,
    Memory,
    Audit,
}

fn paint_icon(p: &egui::Painter, c: Pos2, icon: Icon, color: Color32) {
    let s = Stroke::new(1.6, color);
    match icon {
        Icon::Sessions => {
            p.rect_stroke(Rect::from_center_size(c + vec2(2.0, 2.0), vec2(11.0, 9.0)), CornerRadius::same(2), s, StrokeKind::Middle);
            p.rect_stroke(Rect::from_center_size(c + vec2(-2.0, -2.0), vec2(11.0, 9.0)), CornerRadius::same(2), s, StrokeKind::Middle);
        }
        Icon::Options => {
            for (i, kx) in [-3.0f32, 3.0, -1.0].iter().enumerate() {
                let y = c.y + (i as f32 - 1.0) * 6.0;
                p.line_segment([Pos2::new(c.x - 8.0, y), Pos2::new(c.x + 8.0, y)], s);
                p.circle_filled(Pos2::new(c.x + kx, y), 2.6, color);
            }
        }
        Icon::Connect => {
            p.circle_stroke(c + vec2(-3.5, 0.0), 5.0, s);
            p.circle_stroke(c + vec2(3.5, 0.0), 5.0, s);
        }
        Icon::Evidence => {
            p.rect_stroke(Rect::from_center_size(c + vec2(0.0, 1.0), vec2(16.0, 12.0)), CornerRadius::same(3), s, StrokeKind::Middle);
            p.circle_stroke(c + vec2(0.0, 1.0), 3.2, s);
            p.line_segment([c + vec2(-3.0, -6.0), c + vec2(3.0, -6.0)], s);
        }
        Icon::Remote => {
            // three computers joined by lines
            let (a, b, c2) = (c + vec2(0.0, -6.0), c + vec2(-7.0, 5.0), c + vec2(7.0, 5.0));
            p.line_segment([a, b], s);
            p.line_segment([a, c2], s);
            p.line_segment([b, c2], s);
            for n in [a, b, c2] {
                p.circle_filled(n, 2.8, color);
            }
        }
        Icon::Logs => {
            p.line_segment([c + vec2(-7.0, -5.0), c + vec2(-2.0, 0.0)], s);
            p.line_segment([c + vec2(-2.0, 0.0), c + vec2(-7.0, 5.0)], s);
            p.line_segment([c + vec2(1.0, 6.0), c + vec2(8.0, 6.0)], s);
        }
        Icon::Memory => {
            // a bookmark: remembered for later
            let (tl, tr, bl, br, notch) = (c + vec2(-6.0, -8.0), c + vec2(6.0, -8.0), c + vec2(-6.0, 8.0), c + vec2(6.0, 8.0), c + vec2(0.0, 2.0));
            p.line_segment([tl, tr], s);
            p.line_segment([tl, bl], s);
            p.line_segment([tr, br], s);
            p.line_segment([bl, notch], s);
            p.line_segment([br, notch], s);
        }
        Icon::Audit => {
            // a clipboard with a checkmark: a record that something was asked for and done
            p.rect_stroke(Rect::from_center_size(c + vec2(0.0, 1.0), vec2(14.0, 16.0)), CornerRadius::same(2), s, StrokeKind::Middle);
            p.rect_stroke(Rect::from_center_size(c + vec2(0.0, -8.0), vec2(6.0, 3.0)), CornerRadius::same(1), s, StrokeKind::Middle);
            p.line_segment([c + vec2(-3.5, 2.0), c + vec2(-1.0, 5.0)], s);
            p.line_segment([c + vec2(-1.0, 5.0), c + vec2(4.0, -2.0)], s);
        }
    }
}

pub fn nav_item(ui: &mut Ui, icon: Icon, label: &str, selected: bool, badge: Option<&str>) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();
    let inner = rect.shrink2(vec2(0.0, 2.0));
    if selected {
        p.rect_filled(inner, CornerRadius::same(10), ACCENT.gamma_multiply(0.13));
        let bar = Rect::from_min_size(inner.left_top() + vec2(0.0, 9.0), vec2(3.0, inner.height() - 18.0));
        p.rect_filled(bar, CornerRadius::same(2), ACCENT);
    } else if hovered {
        p.rect_filled(inner, CornerRadius::same(10), Color32::from_white_alpha(8));
    }
    let color = if selected { ACCENT } else if hovered { TEXT } else { MUTED };
    paint_icon(p, Pos2::new(inner.left() + 28.0, inner.center().y), icon, color);
    let font = if selected { FontId::new(15.0, bold_family()) } else { FontId::proportional(15.0) };
    p.text(Pos2::new(inner.left() + 50.0, inner.center().y), Align2::LEFT_CENTER, label, font, if selected { TEXT } else { color });
    if let Some(b) = badge {
        let r = Rect::from_center_size(Pos2::new(inner.right() - 22.0, inner.center().y), vec2(24.0, 18.0));
        p.rect_filled(r, CornerRadius::same(9), ACCENT.gamma_multiply(0.2));
        p.text(r.center(), Align2::CENTER_CENTER, b, FontId::proportional(12.0), ACCENT);
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// The mark: a target ring with a dot, "pointing" at something.
pub fn brand(ui: &mut Ui) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(10), ACCENT);
        let c = rect.center();
        let dark = Color32::from_rgb(6, 20, 32);
        p.circle_stroke(c, 9.0, Stroke::new(2.2, dark));
        p.circle_filled(c, 3.2, dark);
        for d in [vec2(0.0, -13.0), vec2(0.0, 13.0), vec2(-13.0, 0.0), vec2(13.0, 0.0)] {
            let a = c + d * 0.62;
            let b = c + d * 0.98;
            p.line_segment([a, b], Stroke::new(2.0, dark));
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(bold("AIB", 19.0));
            ui.label(RichText::new("AI 浏览器控制台").size(11.5).color(MUTED));
        });
    });
}

/// One row of the step list: a status dot, the step number, the tool, how long it took.
pub fn step_row(ui: &mut Ui, selected: bool, ok: bool, n: u64, tool: &str, ms: u64) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(8), ACCENT.gamma_multiply(0.14));
        p.rect_filled(Rect::from_min_size(rect.left_top() + vec2(0.0, 7.0), vec2(3.0, rect.height() - 14.0)), CornerRadius::same(2), ACCENT);
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(8), Color32::from_white_alpha(8));
    }
    let y = rect.center().y;
    p.circle_filled(Pos2::new(rect.left() + 16.0, y), 4.0, if ok { GOOD } else { BAD });
    p.text(Pos2::new(rect.left() + 30.0, y), Align2::LEFT_CENTER, n.to_string(), FontId::monospace(12.0), DIM);
    p.text(Pos2::new(rect.left() + 58.0, y - 1.0), Align2::LEFT_CENTER, tool, FontId::proportional(14.5), if selected { Color32::WHITE } else { TEXT });
    p.text(Pos2::new(rect.right() - 10.0, y), Align2::RIGHT_CENTER, format!("{ms} ms"), FontId::monospace(11.5), DIM);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}
