//! What the documents share: the business and client details, the page border, the header
//! (logo, business name and contact details) and the payment details box.
//! Ported from `pdf-assets.js` and the matching methods of the original app's generators.

use inv_core::dates::{clean_date_format, format_stored};

use super::afm::Font;
use super::document::{Document, TextOptions};

/// How much taller than one line `text` is when wrapped to `width` in the current font
/// (0 for one line or none).
pub(crate) fn extra_lines_height(doc: &Document, text: &str, width: f64) -> f64 {
    (doc.height_of_string(text, width) - doc.current_line_height(true)).max(0.0)
}

/// The business details printed on documents (Business Info).
#[derive(Clone, Debug, Default)]
pub struct Business {
    pub name: String,
    pub address: String,
    pub email: String,
    pub phone: String,
    /// The uploaded logo's file contents; None = no logo (the business name moves left).
    /// (The original app printed a default DevTest logo here; DN Invoicing prints none.)
    pub logo: Option<Vec<u8>>,
    /// The full-page background (letterhead) image's file contents.
    pub background: Option<Vec<u8>>,
    pub payment_details: String,
    pub currency: String,
    pub tax_enabled: bool,
    /// What tax is called, e.g. "VAT" (blank = "VAT").
    pub tax_name: String,
    pub date_format: String,
    /// Print product pictures beside lines on invoices / quotes.
    pub invoice_pictures: bool,
    pub quote_pictures: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Client {
    pub name: String,
    pub company: String,
    pub email: String,
    pub address: String,
}

/// A document being drawn, with the business it's for.
pub(crate) struct Base<'a> {
    pub doc: Document,
    pub business: &'a Business,
}

impl<'a> Base<'a> {
    /// A new US Letter document with 50pt margins and the background, if the business has one,
    /// on every page (`setupPageBackground`).
    pub fn new(business: &'a Business) -> Self {
        let mut doc = Document::new();
        if let Some(bytes) = &business.background {
            if let Ok(image) = doc.open_image(bytes) {
                doc.set_background(image);
            }
        }
        Self { doc, business }
    }

    /// A stored date (or `YYYY-MM-DD`) in the format chosen under Business Info.
    pub fn format_date(&self, value: &str) -> String {
        format_stored(value, clean_date_format(Some(&self.business.date_format)))
    }

    /// The thin page border, left off when there's a background (it has its own design).
    pub fn add_page_border(&mut self) {
        if self.doc.has_background() {
            return;
        }
        self.doc.rect(30.0, 30.0, 552.0, 732.0).stroke_color("#2c3e50").line_width(1.5).stroke();
    }

    /// A new page with its border. Returns where content starts.
    pub fn new_page(&mut self) -> f64 {
        self.doc.add_page();
        self.add_page_border();
        60.0
    }

    /// Logo (if uploaded), business name and contact details, and the line under them.
    ///
    /// The original places each line at a fixed height (name 50, address 70, email 83, phone
    /// 96, line 125), so a name or address that wraps overlaps the next line. Here each line
    /// starts below the one before; single-line details land exactly where the original puts
    /// them. Returns how far the header grew past the original's line at 125 (0 normally), so
    /// the rest of the page can move down by the same amount.
    pub fn add_header(&mut self) -> f64 {
        let has_logo = match self.business.logo.as_deref().map(|bytes| self.doc.open_image(bytes)) {
            Some(Ok(image)) => {
                self.doc.image_width(image, 50.0, 45.0, 80.0);
                true
            }
            _ => false,
        };
        let text_x = if has_logo { 140.0 } else { 50.0 };
        let b = self.business;
        let name = if b.name.is_empty() { "Your Business Name" } else { b.name.as_str() };
        let d = &mut self.doc;
        d.font_size(16.0).font(Font::HelveticaBold).fill_color("#000000");
        let mut y = 70.0 + extra_lines_height(d, name, 200.0);
        d.text(name, text_x, 50.0, TextOptions::width(200.0));
        d.font(Font::Helvetica).font_size(9.0).fill_color("#666666");
        for line in [&b.address, &b.email] {
            d.text(line, text_x, y, TextOptions::width(200.0));
            y += 13.0 + extra_lines_height(d, line, 200.0);
        }
        d.text(&b.phone, text_x, y, TextOptions::width(200.0));
        let shift = y - 96.0 + extra_lines_height(d, &b.phone, 200.0);
        d.stroke_color("#e0e0e0").line_width(1.0).move_to(50.0, 125.0 + shift).line_to(550.0, 125.0 + shift).stroke();
        shift
    }

    /// The business's payment instructions in a shaded box starting at y, on a new page if it
    /// won't fit above `bottom` (`drawPaymentDetails`). Returns the y just below the box.
    pub fn draw_payment_details(&mut self, y: f64, bottom: f64) -> f64 {
        let text = self.business.payment_details.trim().to_string();
        if text.is_empty() {
            return y;
        }
        let (width, padding) = (500.0, 10.0);
        self.doc.font(Font::Helvetica).font_size(9.0);
        let text_height = self.doc.height_of_string(&text, width - padding * 2.0 - 4.0);
        let box_height = padding + 14.0 + text_height + padding;
        let mut y = y;
        if y + box_height > bottom {
            y = self.new_page();
        }
        let d = &mut self.doc;
        d.shade(50.0, y, width, box_height, "#f4f6f8");
        d.rect(50.0, y, 4.0, box_height).fill("#2c3e50");
        d.font_size(9.0).font(Font::HelveticaBold).fill_color("#2c3e50").text("PAYMENT DETAILS", 50.0 + padding + 4.0, y + padding, TextOptions::default());
        d.font(Font::Helvetica).fill_color("#333333").text(&text, 50.0 + padding + 4.0, y + padding + 14.0, TextOptions::width(width - padding * 2.0 - 4.0));
        y + box_height
    }
}
