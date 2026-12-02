//! Reusable widgets: pills, section headers, key/value rows, toggles and the progress bar.
//! Copied from the 7D2D Server Manager; not all are used yet.
#![allow(dead_code)]

use egui::{Color32, CornerRadius, Response, Sense, Stroke, Ui, pos2, vec2};

use crate::theme;

/// Letter-spaced caps for small labels ("P L A Y E R S" look, but subtler).
pub fn spaced(s: &str) -> String {
    s.to_uppercase().chars().flat_map(|c| [c, '\u{200A}']).collect::<String>().trim_end().to_string()
}

/// The app's progress bar: the percentage centred in the bar in the accent colour, and black
/// wherever the fill has passed under it - the text is painted twice, each copy clipped to its
/// side of the fill edge, so it stays readable at every value. `label` overrides the text.
pub fn progress_bar(ui: &mut Ui, fraction: f32, label: Option<&str>) -> Response {
    let fraction = fraction.clamp(0.0, 1.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter();
    let r = CornerRadius::same(6);
    p.rect_filled(rect, r, theme::TRACK);
    let fill_x = rect.left() + rect.width() * fraction;
    if fraction > 0.0 {
        let fill = egui::Rect::from_min_max(rect.min, pos2(fill_x.max(rect.left() + 6.0), rect.bottom()));
        p.rect_filled(fill, r, theme::accent());
    }
    let text = label.map(str::to_string).unwrap_or_else(|| format!("{:.0}%", fraction * 100.0));
    let font = theme::strong(12.5);
    let galley = p.layout_no_wrap(text.clone(), font.clone(), theme::accent());
    let at = rect.center() - galley.size() / 2.0;
    // Unfilled side: accent text on the track.
    let right = egui::Rect::from_min_max(pos2(fill_x, rect.top()), rect.max);
    ui.painter().with_clip_rect(right).galley(at, galley, theme::accent());
    // Filled side: black text on the accent fill.
    let left = egui::Rect::from_min_max(rect.min, pos2(fill_x, rect.bottom()));
    let dark = ui.painter().layout_no_wrap(text, font, Color32::BLACK);
    ui.painter().with_clip_rect(left).galley(at, dark, Color32::BLACK);
    resp
}

/// Fixed-size rounded badge. Painted directly so it never stretches to fill a row.
pub fn pill(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), theme::strong(11.0), color);
    let size = galley.size() + vec2(20.0, 6.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect(rect, CornerRadius::same(255), color.gamma_multiply(0.14),
        Stroke::new(1.0, color.gamma_multiply(0.45)), egui::StrokeKind::Inside);
    p.galley(rect.center() - galley.size() / 2.0, galley, color);
    resp
}

pub fn section_title(ui: &mut Ui, icon: &str, title: &str) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(icon).font(theme::icon_font(15.0)).color(theme::accent()));
        ui.label(egui::RichText::new(title).font(theme::strong(15.0)));
    });
    ui.add_space(6.0);
}

pub fn icon_text(icon: &str, text: &str) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.append(icon, 0.0, egui::TextFormat::simple(theme::icon_font(14.0), theme::TEXT));
    job.append(text, 8.0, egui::TextFormat::simple(egui::FontId::proportional(14.0), theme::TEXT));
    job
}

/// Two-column "LABEL ........ value" row used in identity cards.
pub fn kv_row(ui: &mut Ui, key: &str, value: &str) {
    ui.label(egui::RichText::new(spaced(key)).font(theme::strong(11.0)).color(theme::FAINT));
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let shown = if value.trim().is_empty() { "—" } else { value };
        ui.label(egui::RichText::new(shown).monospace().color(theme::TEXT));
    });
    ui.end_row();
}

/// iOS-style on/off switch (bigger and clearer than a checkbox). Returns a response whose
/// `changed()` is true when the user flipped it; `on` is updated in place.
pub fn toggle(ui: &mut Ui, on: &mut bool, enabled: bool, color: Color32) -> Response {
    let size = vec2(46.0, 24.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    if enabled && resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_responsive(resp.id, *on);
        let off_fill = Color32::from_rgb(0x2A, 0x30, 0x3C);
        let fill = if enabled { lerp_color(off_fill, color, t) } else { lerp_color(off_fill, color.gamma_multiply(0.45), t) };
        let p = ui.painter();
        p.rect(rect, CornerRadius::same(255), fill, Stroke::new(1.0, if *on { color } else { theme::BORDER }), egui::StrokeKind::Inside);
        let r = rect.height() / 2.0 - 3.0;
        let x = egui::lerp((rect.left() + r + 3.0)..=(rect.right() - r - 3.0), t);
        p.circle_filled(pos2(x, rect.center().y), r, if enabled { Color32::WHITE } else { Color32::from_gray(170) });
    }
    if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}
