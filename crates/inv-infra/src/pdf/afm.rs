//! Font measurements for the two built-in PDF fonts the documents use (Helvetica and
//! Helvetica-Bold), read from Adobe's AFM files exactly the way PDFKit reads them, so text
//! widths, wrapping and alignment come out the same as the original app's PDFs.
//! Ported from PDFKit's `AFMFont` and `StandardFont` (pdfkit/js/pdfkit.js).

use std::collections::HashMap;
use std::sync::OnceLock;

const HELVETICA: &str = include_str!("../../assets/afm/Helvetica.afm");
const HELVETICA_BOLD: &str = include_str!("../../assets/afm/Helvetica-Bold.afm");
/// PDFKit's `characters` table: the glyph name for each WinAnsi code 0-255.
const WINANSI_GLYPHS: &str = include_str!("../../assets/afm/winansi-glyphs.txt");

/// PDFKit's `WIN_ANSI_MAP`: Unicode characters that WinAnsi keeps in 128-159.
const WIN_ANSI_MAP: [(u32, u8); 27] = [
    (402, 131), (8211, 150), (8212, 151), (8216, 145), (8217, 146), (8218, 130), (8220, 147),
    (8221, 148), (8222, 132), (8224, 134), (8225, 135), (8226, 149), (8230, 133), (8364, 128),
    (8240, 137), (8249, 139), (8250, 155), (710, 136), (8482, 153), (338, 140), (339, 156),
    (732, 152), (352, 138), (353, 154), (376, 159), (381, 142), (382, 158),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Font {
    Helvetica,
    HelveticaBold,
}

impl Font {
    pub fn base_name(self) -> &'static str {
        match self {
            Font::Helvetica => "Helvetica",
            Font::HelveticaBold => "Helvetica-Bold",
        }
    }

    pub fn metrics(self) -> &'static Metrics {
        static REGULAR: OnceLock<Metrics> = OnceLock::new();
        static BOLD: OnceLock<Metrics> = OnceLock::new();
        match self {
            Font::Helvetica => REGULAR.get_or_init(|| Metrics::parse(HELVETICA)),
            Font::HelveticaBold => BOLD.get_or_init(|| Metrics::parse(HELVETICA_BOLD)),
        }
    }
}

pub struct Metrics {
    pub ascender: f64,
    pub descender: f64,
    pub cap_height: f64,
    pub line_gap: f64,
    /// Width of each WinAnsi code (0 for .notdef).
    widths: [f64; 256],
    /// Kerning between two WinAnsi codes.
    kerning: HashMap<(u8, u8), f64>,
}

fn glyph_names() -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| WINANSI_GLYPHS.split_whitespace().map(str::to_string).collect())
}

/// PDFKit's encoding of a UTF-16 code unit: WinAnsi code, or the low byte of anything else
/// (PDFKit prints those as hex, which comes out wrong too; they can't show in these fonts).
fn code_of(unit: u16) -> u8 {
    let u = unit as u32;
    WIN_ANSI_MAP.iter().find(|(c, _)| *c == u).map(|(_, b)| *b).unwrap_or(if u < 256 { u as u8 } else { 0 })
}

/// The WinAnsi codes for a string, one per UTF-16 unit as in JavaScript.
pub fn encode(text: &str) -> Vec<u8> {
    text.encode_utf16().map(code_of).collect()
}

impl Metrics {
    fn parse(afm: &str) -> Self {
        let mut attributes: HashMap<&str, &str> = HashMap::new();
        let mut glyph_widths: HashMap<&str, f64> = HashMap::new();
        let mut kern_pairs: HashMap<(&str, &str), f64> = HashMap::new();
        let mut section = "";
        for line in afm.lines() {
            if let Some(rest) = line.strip_prefix("Start") {
                section = rest.split_whitespace().next().unwrap_or("");
                continue;
            }
            if line.starts_with("End") {
                section = "";
                continue;
            }
            match section {
                "FontMetrics" => {
                    if let Some((k, v)) = line.split_once(char::is_whitespace) {
                        attributes.entry(k).or_insert(v.trim());
                    }
                }
                "CharMetrics" => {
                    let mut name = None;
                    let mut wx = None;
                    for part in line.split(';') {
                        let mut it = part.split_whitespace();
                        match (it.next(), it.next()) {
                            (Some("N"), Some(n)) => name = Some(n),
                            (Some("WX"), Some(w)) => wx = w.parse().ok(),
                            _ => {}
                        }
                    }
                    if let (Some(n), Some(w)) = (name, wx) {
                        glyph_widths.insert(n, w);
                    }
                }
                "KernPairs" => {
                    let parts: Vec<&str> = line.split_whitespace().collect();
                    if parts.len() == 4 && parts[0] == "KPX" {
                        if let Ok(v) = parts[3].parse() {
                            kern_pairs.insert((parts[1], parts[2]), v);
                        }
                    }
                }
                _ => {}
            }
        }
        let num = |k: &str| attributes.get(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        let bbox: Vec<f64> = attributes.get("FontBBox").unwrap_or(&"0 0 0 0").split_whitespace().filter_map(|v| v.parse().ok()).collect();
        let (ascender, descender) = (num("Ascender"), num("Descender"));

        let names = glyph_names();
        let mut widths = [0.0; 256];
        for (code, name) in names.iter().enumerate().take(256) {
            widths[code] = glyph_widths.get(name.as_str()).copied().unwrap_or(0.0);
        }
        let mut kerning = HashMap::new();
        for (l, left) in names.iter().enumerate().take(256) {
            for (r, right) in names.iter().enumerate().take(256) {
                if let Some(k) = kern_pairs.get(&(left.as_str(), right.as_str())) {
                    kerning.insert((l as u8, r as u8), *k);
                }
            }
        }
        Metrics {
            ascender,
            descender,
            cap_height: num("CapHeight"),
            line_gap: bbox.get(3).unwrap_or(&0.0) - bbox.get(1).unwrap_or(&0.0) - (ascender - descender),
            widths,
            kerning,
        }
    }

    /// Each code's advance in 1/1000 em: its width plus the kerning with the next code.
    pub fn advances(&self, codes: &[u8]) -> Vec<f64> {
        (0..codes.len())
            .map(|i| {
                let kern = codes.get(i + 1).and_then(|next| self.kerning.get(&(codes[i], *next))).copied().unwrap_or(0.0);
                self.widths[codes[i] as usize] + kern
            })
            .collect()
    }

    pub fn width_of_code(&self, code: u8) -> f64 {
        self.widths[code as usize]
    }

    /// `widthOfString`: the width of `text` at `size` points, kerning included.
    pub fn width_of(&self, text: &str, size: f64) -> f64 {
        self.advances(&encode(text)).iter().fold(0.0, |s, a| s + a) * size / 1000.0
    }

    /// `lineHeight(size, includeGap)`.
    pub fn line_height(&self, size: f64, include_gap: bool) -> f64 {
        let gap = if include_gap { self.line_gap } else { 0.0 };
        (self.ascender + gap - self.descender) / 1000.0 * size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_match_pdfkit() {
        // Values printed by PDFKit: doc.font('Helvetica').fontSize(9).widthOfString(...)
        let m = Font::Helvetica.metrics();
        assert_eq!(glyph_names().len(), 256);
        assert_eq!(m.line_gap, 231.0);
        assert!((m.line_height(9.0, true) - 10.404).abs() < 1e-9);
        assert!((m.width_of("Hello", 9.0) - 20.502).abs() < 1e-9);
        // "AV" kerns (-70): 667 + 667 - 70
        assert!((m.width_of("AV", 10.0) - 12.64).abs() < 1e-9);
        assert!((m.width_of("Thank you for your business!", 10.0) - 127.49).abs() < 1e-9);
        assert!((Font::HelveticaBold.metrics().width_of("INVOICE", 28.0) - 113.736).abs() < 1e-9);
        assert_eq!(encode("€–é"), vec![128, 150, 233]);
    }
}
