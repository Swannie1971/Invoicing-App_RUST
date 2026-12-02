//! Look & feel: dark graphite surfaces, emerald accent, Segoe UI text and the Windows 11
//! Segoe Fluent icon font - all loaded from C:\Windows\Fonts, so nothing to bundle.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, TextStyle};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

pub const BG: Color32 = Color32::from_rgb(0x0E, 0x10, 0x14);
pub const SIDEBAR: Color32 = Color32::from_rgb(0x13, 0x16, 0x1C);
pub const CARD: Color32 = Color32::from_rgb(0x18, 0x1C, 0x24);
pub const CARD_HOVER: Color32 = Color32::from_rgb(0x1F, 0x24, 0x2E);
pub const BORDER: Color32 = Color32::from_rgb(0x26, 0x2B, 0x36);
pub const TRACK: Color32 = Color32::from_rgb(0x24, 0x29, 0x33);
pub const TEXT: Color32 = Color32::from_rgb(0xE6, 0xE8, 0xEE);
pub const MUTED: Color32 = Color32::from_rgb(0x8B, 0x93, 0xA5);
pub const FAINT: Color32 = Color32::from_rgb(0x5C, 0x63, 0x73);

pub const ACCENT: Color32 = Color32::from_rgb(0x34, 0xD3, 0x99); // emerald
pub const GREEN: Color32 = Color32::from_rgb(0x4A, 0xDE, 0x80);
pub const AMBER: Color32 = Color32::from_rgb(0xFB, 0xBF, 0x24);
pub const RED: Color32 = Color32::from_rgb(0xF8, 0x71, 0x71);
pub const BLUE: Color32 = Color32::from_rgb(0x60, 0xA5, 0xFA);
pub const VIOLET: Color32 = Color32::from_rgb(0xA7, 0x8B, 0xFA);
pub const RUST: Color32 = Color32::from_rgb(0xF9, 0x73, 0x16);

pub const RADIUS: u8 = 10;
pub const GAP: f32 = 16.0;

/// Font family holding the Segoe Fluent icon glyphs (private-use codepoints).
pub const ICON_FAMILY: &str = "icons";

pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);

    // The app is dark only. egui otherwise follows Windows' light/dark setting, and on a PC in
    // light mode (e.g. Windows Server) it switched to its own light widgets: white buttons and
    // text boxes with pale text. Force dark, and style both of egui's styles the same way so a
    // light-mode system can never show the unstyled one.
    ctx.set_theme(egui::ThemePreference::Dark);
    // Debug builds only: INV_LIGHT_TEST=1 selects egui's light style, as a light-mode Windows
    // would, to check it looks identical.
    #[cfg(debug_assertions)]
    if std::env::var("INV_LIGHT_TEST").is_ok() {
        ctx.set_theme(egui::ThemePreference::Light);
    }
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(11.5)),
            (TextStyle::Body, FontId::proportional(14.0)),
            (TextStyle::Button, FontId::proportional(14.0)),
            (TextStyle::Heading, FontId::proportional(22.0)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();

        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 30.0;
        // Solid scrollbars beside the content, not floating over it (which covered text fields).
        style.spacing.scroll = egui::style::ScrollStyle::solid();

        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.window_corner_radius = CornerRadius::same(RADIUS);
        v.menu_corner_radius = CornerRadius::same(8);
        v.extreme_bg_color = Color32::from_rgb(0x0B, 0x0D, 0x11);
        v.faint_bg_color = CARD_HOVER;
        v.code_bg_color = Color32::from_rgb(0x0B, 0x0D, 0x11);
        v.hyperlink_color = ACCENT;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = ACCENT.linear_multiply(0.35);
        v.selection.stroke = Stroke::new(1.0, ACCENT);

        let r = CornerRadius::same(7);
        let w = &mut v.widgets;
        w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        w.noninteractive.fg_stroke = Stroke::new(1.0, MUTED);
        w.noninteractive.corner_radius = r;
        for (state, fill, stroke) in [
            (&mut w.inactive, Color32::from_rgb(0x22, 0x27, 0x31), BORDER),
            (&mut w.hovered, Color32::from_rgb(0x2A, 0x30, 0x3C), Color32::from_rgb(0x3A, 0x41, 0x50)),
            (&mut w.active, Color32::from_rgb(0x31, 0x38, 0x46), ACCENT),
            (&mut w.open, Color32::from_rgb(0x2A, 0x30, 0x3C), BORDER),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0, stroke);
            state.fg_stroke = Stroke::new(1.0, TEXT);
            state.corner_radius = r;
            state.expansion = 0.0;
        }
    });
}

/// The accent colours to choose from (Settings → Appearance): (key saved in settings.json,
/// name shown, colour). The accent is used for the menu, highlights, selections, links and
/// buttons under the mouse; status colours (Paid, Overdue...) keep their own.
pub const ACCENTS: [(&str, &str, Color32); 7] = [
    ("emerald", "Emerald (the app's green)", ACCENT),
    ("blue", "Blue", BLUE),
    ("violet", "Violet", VIOLET),
    ("teal", "Teal", Color32::from_rgb(0x2D, 0xD4, 0xBF)),
    ("amber", "Amber", AMBER),
    ("orange", "Orange", RUST),
    ("rose", "Rose", Color32::from_rgb(0xFB, 0x71, 0x85)),
];

/// The accent in use (0xRRGGBB), emerald until `set_accent` is called.
static CURRENT_ACCENT: AtomicU32 = AtomicU32::new(0x34D399);

/// The accent colour in use: use this rather than `ACCENT` so the chosen colour shows.
pub fn accent() -> Color32 {
    let v = CURRENT_ACCENT.load(Ordering::Relaxed);
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Makes `key`'s colour the accent: everything drawn with `accent()`, plus egui's own
/// selections, links and controls under the mouse (or pressed). Unknown keys get emerald.
pub fn set_accent(ctx: &egui::Context, key: &str) {
    let colour = ACCENTS.iter().find(|(k, _, _)| *k == key).unwrap_or(&ACCENTS[0]).2;
    CURRENT_ACCENT.store(u32::from_be_bytes([0, colour.r(), colour.g(), colour.b()]), Ordering::Relaxed);
    let base = Color32::from_rgb(0x2A, 0x30, 0x3C);
    let (hover_fill, press_fill) = (mix(base, colour, 0.28), mix(base, colour, 0.4));
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.hyperlink_color = colour;
        v.selection.bg_fill = colour.linear_multiply(0.35);
        v.selection.stroke = Stroke::new(1.0, colour);
        let w = &mut v.widgets;
        w.hovered.bg_fill = hover_fill;
        w.hovered.weak_bg_fill = hover_fill;
        w.hovered.bg_stroke = Stroke::new(1.0, colour);
        w.active.bg_fill = press_fill;
        w.active.weak_bg_fill = press_fill;
        w.active.bg_stroke = Stroke::new(1.0, colour);
    });
    ctx.request_repaint();
}

/// `a` blended `t` of the way towards `b`.
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::path::Path::new(r"C:\Windows\Fonts");
    let mut load = |key: &str, file: &str| -> bool {
        match std::fs::read(dir.join(file)) {
            Ok(bytes) => {
                fonts.font_data.insert(key.to_owned(), Arc::new(FontData::from_owned(bytes)));
                true
            }
            Err(_) => false,
        }
    };

    let ui = load("segoe", "segoeui.ttf");
    let semibold = load("segoe-sb", "seguisb.ttf");
    let mono = load("cascadia", "CascadiaMono.ttf") || load("cascadia", "consola.ttf");
    let icons = load("fluent", "SegoeIcons.ttf") || load("fluent", "segmdl2.ttf");

    if ui {
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "segoe".into());
    }
    if mono {
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "cascadia".into());
    }
    let strong = fonts.families.entry(FontFamily::Name("strong".into())).or_default();
    if semibold {
        strong.push("segoe-sb".into());
    } else if ui {
        strong.push("segoe".into());
    }
    strong.extend(FontDefinitions::default().families[&FontFamily::Proportional].iter().cloned());

    let icon_fam = fonts.families.entry(FontFamily::Name(ICON_FAMILY.into())).or_default();
    if icons {
        icon_fam.push("fluent".into());
    }
    icon_fam.extend(FontDefinitions::default().families[&FontFamily::Proportional].iter().cloned());

    ctx.set_fonts(fonts);
}

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("strong".into()))
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(ICON_FAMILY.into()))
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(RADIUS))
        .inner_margin(Margin::same(18))
}

/// Segoe Fluent Icons codepoints used by the sidebar and pages.
#[allow(dead_code)]
pub mod icon {
    pub const DASHBOARD: &str = "\u{E80F}";
    pub const CLIENTS: &str = "\u{E716}";
    pub const PRODUCTS: &str = "\u{E7B8}";
    pub const QUOTES: &str = "\u{E8A5}";
    pub const INVOICES: &str = "\u{E7C3}";
    pub const PAYMENTS: &str = "\u{E8C7}";
    pub const CREDIT_NOTES: &str = "\u{E7A7}";
    pub const RECURRING: &str = "\u{E8EE}";
    pub const REPORTS: &str = "\u{E9D2}";
    pub const BUSINESS: &str = "\u{E825}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const INFO: &str = "\u{E946}";
    pub const LOCK: &str = "\u{E72E}";
    pub const ADD: &str = "\u{E710}";
    pub const BACKUPS: &str = "\u{E81C}";
    pub const COPY: &str = "\u{E8C8}";
    pub const CHEVRON_DOWN: &str = "\u{E70D}";
    pub const CHEVRON_RIGHT: &str = "\u{E76C}";
}
