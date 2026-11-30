//! Invoice, quote and credit note PDFs (US Letter). A line-by-line port of the original app's
//! `src/services/InvoiceGenerator.js` and the helpers in `pdf-assets.js`: same positions, fonts,
//! colours, wrapping, page breaks, stamps and footer.

use std::collections::HashMap;

use inv_core::dates::format_stored;
use inv_core::lines::Line;
use inv_core::money::{format_currency, round_cents};

use super::afm::Font;
use super::document::{Document, TextOptions};

/// Lowest point content may reach; the footer sits below this.
const CONTENT_BOTTOM: f64 = 695.0;
const PICTURE_SIZE: f64 = 32.0;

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

/// The document's own figures (an invoice, or a quote or credit note in the same shape).
#[derive(Clone, Debug, Default)]
pub struct DocumentData {
    pub number: String,
    /// Stored dates (`YYYY-MM-DD`).
    pub date: String,
    pub due_date: String,
    pub currency: String,
    pub items: Vec<Line>,
    pub subtotal: f64,
    pub tax: f64,
    pub total: f64,
    pub status: String,
    pub notes: String,
    pub site: String,
}

/// What's been paid and credited on an invoice (`paymentStatusFor`).
#[derive(Clone, Copy, Debug, Default)]
pub struct PaymentStatus {
    pub total_paid: f64,
    pub total_credited: f64,
}

pub enum Kind {
    Invoice { payment: Option<PaymentStatus> },
    Quote,
    /// `for_invoice`: the number of the invoice it credits.
    CreditNote { for_invoice: String },
}

struct Options<'a> {
    title: &'a str,
    number_label: &'a str,
    second_date_label: &'a str,
    second_value: Option<String>,
    client_heading: &'a str,
    total_label: &'a str,
    pictures: bool,
    show_status_stamp: bool,
    show_payment_details: bool,
}

/// Draws the document. `pictures`: product pictures (file contents) by service id, used when
/// pictures are switched on for this kind of document.
pub fn render(kind: &Kind, data: &DocumentData, client: &Client, business: &Business, pictures: &HashMap<String, Vec<u8>>) -> Vec<u8> {
    let mut data = data.clone();
    let (options, payment) = match kind {
        Kind::Invoice { payment } => (
            Options {
                title: "INVOICE",
                number_label: "Invoice Number:",
                second_date_label: "Due Date:",
                second_value: None,
                client_heading: "BILL TO",
                total_label: "TOTAL:",
                pictures: business.invoice_pictures,
                show_status_stamp: true,
                show_payment_details: true,
            },
            *payment,
        ),
        Kind::Quote => (
            Options {
                title: "QUOTATION",
                number_label: "Quote Number:",
                second_date_label: "Valid Until:",
                second_value: None,
                client_heading: "QUOTE FOR",
                total_label: "TOTAL:",
                pictures: business.quote_pictures,
                show_status_stamp: false,
                show_payment_details: false,
            },
            None,
        ),
        Kind::CreditNote { for_invoice } => {
            // The reason is printed as the notes
            data.notes = if data.notes.is_empty() { String::new() } else { format!("Reason: {}", data.notes) };
            (
                Options {
                    title: "CREDIT NOTE",
                    number_label: "Credit Note No:",
                    second_date_label: "For Invoice:",
                    second_value: Some(for_invoice.clone()),
                    client_heading: "CREDIT TO",
                    total_label: "CREDIT:",
                    pictures: false,
                    show_status_stamp: false,
                    show_payment_details: false,
                },
                None,
            )
        }
    };
    Generator::new(business).document(&data, client, &options, payment, pictures)
}

struct Generator<'a> {
    doc: Document,
    business: &'a Business,
}

impl<'a> Generator<'a> {
    fn new(business: &'a Business) -> Self {
        let mut doc = Document::new();
        // setupPageBackground: on every page, behind everything
        if let Some(bytes) = &business.background {
            if let Ok(image) = doc.open_image(bytes) {
                doc.set_background(image);
            }
        }
        Self { doc, business }
    }

    fn format_date(&self, value: &str) -> String {
        format_stored(value, inv_core::dates::clean_date_format(Some(&self.business.date_format)))
    }

    fn document(
        mut self,
        data: &DocumentData,
        client: &Client,
        options: &Options,
        payment: Option<PaymentStatus>,
        pictures: &HashMap<String, Vec<u8>>,
    ) -> Vec<u8> {
        self.add_page_border();
        self.add_header();
        let client_bottom = self.add_client_info(client, data, options);

        let pictures = if options.pictures { pictures.clone() } else { HashMap::new() };
        let y = self.add_items_table(data, 260.0_f64.max(client_bottom + 25.0), &pictures);
        let totals = self.add_totals(data, y + 15.0, payment, options.total_label);

        if options.show_status_stamp {
            self.add_status_stamp(data, totals.0, payment);
        }

        let mut bottom = totals.1;
        if !data.notes.is_empty() {
            self.add_notes(&data.notes, totals.1 + 25.0);
            bottom = self.doc.y;
        }

        // How to pay: not on quotes, and not once the invoice is paid
        if options.show_payment_details && data.status != "paid" {
            self.draw_payment_details(bottom + 25.0);
        }

        self.add_footers();
        self.doc.finish()
    }

    fn add_page_border(&mut self) {
        // A background image brings its own design, so no border on top of it
        if self.doc.has_background() {
            return;
        }
        self.doc.rect(30.0, 30.0, 552.0, 732.0).stroke_color("#2c3e50").line_width(1.5).stroke();
    }

    fn new_page(&mut self) -> f64 {
        self.doc.add_page();
        self.add_page_border();
        60.0
    }

    fn add_header(&mut self) {
        // The uploaded logo, if any (no default logo, unlike the original app)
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
        d.font_size(16.0).font(Font::HelveticaBold).fill_color("#000000").text(name, text_x, 50.0, TextOptions::width(200.0));
        d.font(Font::Helvetica).font_size(9.0).fill_color("#666666");
        d.text(&b.address, text_x, 70.0, TextOptions::width(200.0));
        d.text(&b.email, text_x, 83.0, TextOptions::width(200.0));
        d.text(&b.phone, text_x, 96.0, TextOptions::width(200.0));

        d.stroke_color("#e0e0e0").line_width(1.0).move_to(50.0, 125.0).line_to(550.0, 125.0).stroke();
    }

    /// Returns the y below the client details.
    fn add_client_info(&mut self, client: &Client, data: &DocumentData, options: &Options) -> f64 {
        let date = self.format_date(&data.date);
        let second = options.second_value.clone().unwrap_or_else(|| self.format_date(&data.due_date));
        let d = &mut self.doc;
        d.font_size(28.0).font(Font::HelveticaBold).fill_color("#2c3e50").text(options.title, 350.0, 45.0, TextOptions::right(200.0));

        let (box_top, box_left) = (85.0, 380.0);
        d.font_size(9.0).font(Font::HelveticaBold).fill_color("#000000");
        d.text(options.number_label, box_left, box_top, TextOptions::default());
        d.text("Date:", box_left, box_top + 15.0, TextOptions::default());
        d.text(options.second_date_label, box_left, box_top + 30.0, TextOptions::default());
        d.font(Font::Helvetica).fill_color("#666666");
        d.text(&data.number, box_left + 80.0, box_top, TextOptions::default());
        d.text(&date, box_left + 80.0, box_top + 15.0, TextOptions::default());
        d.text(&second, box_left + 80.0, box_top + 30.0, TextOptions::default());

        let bill_to_top = 150.0;
        d.font_size(10.0).font(Font::HelveticaBold).fill_color("#2c3e50").text(options.client_heading, 50.0, bill_to_top, TextOptions::default());
        d.font(Font::Helvetica).font_size(10.0).fill_color("#000000").text(&client.name, 50.0, bill_to_top + 20.0, TextOptions::default());

        let mut current_y = bill_to_top + 33.0;
        if !client.company.is_empty() {
            d.font_size(9.0).fill_color("#666666").text(&client.company, 50.0, current_y, TextOptions::default());
            current_y += 13.0;
        }
        d.font_size(9.0).fill_color("#666666").text(&client.email, 50.0, current_y, TextOptions::default());
        current_y += 13.0;
        if !client.address.is_empty() {
            d.text(&client.address, 50.0, current_y, TextOptions::width(280.0));
            current_y = d.y;
        }

        // Job / site, to the right of the client details
        if !data.site.is_empty() {
            d.font_size(10.0).font(Font::HelveticaBold).fill_color("#2c3e50").text("JOB / SITE", 350.0, bill_to_top, TextOptions::width(200.0));
            d.font(Font::Helvetica).font_size(9.0).fill_color("#000000").text(&data.site, 350.0, bill_to_top + 20.0, TextOptions::width(200.0));
            current_y = current_y.max(d.y);
        }
        current_y
    }

    /// Where to draw text (in the current font and size) so its capital letters sit centred
    /// in the space from `top`, `height` high (`capCentredY`).
    fn cap_centred_y(&self, top: f64, height: f64, lines: f64) -> f64 {
        let size = self.doc.current_font_size();
        let m = self.doc.current_font().metrics();
        let ascent = m.ascender / 1000.0 * size;
        let cap = if m.cap_height != 0.0 { m.cap_height } else { m.ascender } / 1000.0 * size;
        let text_height = (lines - 1.0) * self.doc.current_line_height(true) + cap;
        top + (height - text_height) / 2.0 - (ascent - cap)
    }

    /// Starts a new page if `height` won't fit below `y`. Returns where to draw.
    fn ensure_space(&mut self, y: f64, height: f64) -> f64 {
        if y + height <= CONTENT_BOTTOM { y } else { self.new_page() }
    }

    fn add_table_header(&mut self, y: f64) -> f64 {
        let d = &mut self.doc;
        d.rect(50.0, y, 500.0, 20.0).fill("#2c3e50");
        d.font_size(9.0).font(Font::HelveticaBold).fill_color("#ffffff");
        d.text("DESCRIPTION", 55.0, y + 6.0, TextOptions::default());
        d.text("QTY", 315.0, y + 6.0, TextOptions::right(70.0));
        d.text("RATE", 395.0, y + 6.0, TextOptions::right(70.0));
        d.text("AMOUNT", 470.0, y + 6.0, TextOptions::right(75.0));
        y + 30.0
    }

    /// Draws the item rows starting at `table_top`. Returns the y just below the table.
    fn add_items_table(&mut self, data: &DocumentData, table_top: f64, pictures: &HashMap<String, Vec<u8>>) -> f64 {
        let currency = if data.currency.is_empty() { "ZAR" } else { data.currency.as_str() };
        let mut y = self.add_table_header(table_top);
        // With tax switched on, lines it doesn't apply to are marked, e.g. "(no VAT)"
        let mark_untaxed = self.business.tax_enabled && data.items.iter().any(|i| i.taxable);
        let tax_name = if self.business.tax_name.is_empty() { "VAT" } else { self.business.tax_name.as_str() };

        // Pictures that can be read, by service id
        let mut images = HashMap::new();
        for item in &data.items {
            if let Some(id) = &item.service_id {
                if images.contains_key(id) {
                    continue;
                }
                if let Some(bytes) = pictures.get(id) {
                    images.insert(id.clone(), self.doc.open_image(bytes).ok());
                }
            }
        }
        let has_picture = |item: &Line| item.service_id.as_ref().is_some_and(|id| images.contains_key(id));
        // When any line has a picture, every description moves right so they line up
        let indent = if data.items.iter().any(has_picture) { PICTURE_SIZE + 8.0 } else { 0.0 };
        let description_x = 55.0 + indent;
        let description_width = 255.0 - indent;

        for (index, item) in data.items.iter().enumerate() {
            let mut description = item.description.clone();
            if item.is_discount {
                if let Some(p) = item.discount_percent {
                    description.push_str(&format!(" ({p}%)"));
                }
            }
            let untaxed_note = format!("(no {tax_name})");
            if mark_untaxed && !item.taxable && !description.to_lowercase().contains(&untaxed_note.to_lowercase()) {
                description.push(' ');
                description.push_str(&untaxed_note);
            }

            // Long descriptions wrap, so size each row to its text
            self.doc.font_size(9.0).font(Font::Helvetica);
            let picture = item.service_id.as_ref().and_then(|id| images.get(id));
            let text_height = self.doc.height_of_string(&description, description_width);
            let row_height = 22.0_f64.max(text_height + 12.0).max(if picture.is_some() { PICTURE_SIZE + 8.0 } else { 0.0 });

            // Continue on a new page, with the header repeated, when the row won't fit
            if y + row_height > CONTENT_BOTTOM {
                self.new_page();
                y = self.add_table_header(60.0);
            }

            let row_top = y - 6.0;
            if index % 2 == 0 {
                self.doc.shade(50.0, row_top, 500.0, row_height, "#f8f9fa");
            }

            // The picture and the text are centred in the row
            self.doc.font_size(9.0).font(Font::Helvetica);
            let lines = 1.0_f64.max(inv_core::money::js_round(text_height / self.doc.current_line_height(true)));
            let text_y = self.cap_centred_y(row_top, row_height, lines);

            // A picture that couldn't be read leaves the space empty
            if let Some(Some(image)) = picture {
                self.doc.image_fit_centred(*image, 55.0, row_top + (row_height - PICTURE_SIZE) / 2.0, PICTURE_SIZE, PICTURE_SIZE);
            }

            let quantity = if item.is_discount {
                String::new()
            } else {
                match &item.unit {
                    Some(u) => format!("{} {u}", item.quantity),
                    None => format!("{}", item.quantity),
                }
            };
            let rate = if item.is_discount { String::new() } else { format_currency(item.rate, currency) };
            let d = &mut self.doc;
            d.font_size(9.0).font(Font::Helvetica).fill_color("#000000");
            d.text(&description, description_x, text_y, TextOptions::width(description_width));
            // Discounts only show their amount
            d.text(&quantity, 315.0, text_y, TextOptions::right(70.0));
            d.text(&rate, 395.0, text_y, TextOptions::right(70.0));
            d.text(&format_currency(item.amount, currency), 470.0, text_y, TextOptions::right(75.0));

            y += row_height;
        }

        self.doc.stroke_color("#e0e0e0").line_width(1.0).move_to(50.0, y - 1.0).line_to(550.0, y - 1.0).stroke();
        y
    }

    /// Subtotal, tax and total starting at y (or on a new page). Returns (top, bottom).
    fn add_totals(&mut self, data: &DocumentData, y: f64, payment: Option<PaymentStatus>, total_label: &str) -> (f64, f64) {
        // Part-paid or credited invoices also show what's been paid/credited and what's left
        let p = payment.unwrap_or_default();
        let deductions: Vec<(&str, f64)> = [("Amount paid:", round_cents(p.total_paid)), ("Credit notes:", round_cents(p.total_credited))]
            .into_iter()
            .filter(|(_, a)| *a > 0.0)
            .collect();
        let show_balance = !deductions.is_empty();
        let start_y = self.ensure_space(y, if show_balance { 102.0 + deductions.len() as f64 * 18.0 } else { 80.0 });
        let currency = if data.currency.is_empty() { "ZAR" } else { data.currency.as_str() };
        let (label_x, label_width, amount_x, amount_width) = (360.0, 80.0, 445.0, 100.0);

        let d = &mut self.doc;
        d.font_size(9.0).font(Font::Helvetica).fill_color("#666666");
        d.text("Subtotal:", label_x, start_y, TextOptions::right(label_width));
        d.fill_color("#000000").text(&format_currency(data.subtotal, currency), amount_x, start_y, TextOptions::right(amount_width));
        d.fill_color("#666666").text("Tax:", label_x, start_y + 18.0, TextOptions::right(label_width));
        d.fill_color("#000000").text(&format_currency(data.tax, currency), amount_x, start_y + 18.0, TextOptions::right(amount_width));

        let total_y = start_y + 45.0;
        d.rect(350.0, total_y - 5.0, 200.0, 25.0).fill("#2c3e50");
        d.font_size(11.0).font(Font::HelveticaBold);
        let total_text_y = self.cap_centred_y(total_y - 5.0, 25.0, 1.0);
        let d = &mut self.doc;
        d.fill_color("#ffffff").text(total_label, label_x, total_text_y, TextOptions::right(label_width));
        d.text(&format_currency(data.total, currency), amount_x, total_text_y, TextOptions::right(amount_width));

        if !show_balance {
            return (start_y, total_y + 20.0);
        }

        let deducted = deductions.iter().fold(0.0, |s, (_, a)| s + a);
        let balance = round_cents(data.total - deducted).max(0.0);
        let mut line_y = total_y + 32.0;
        d.font_size(9.0).font(Font::Helvetica);
        for (label, amount) in &deductions {
            d.fill_color("#666666").text(label, label_x, line_y, TextOptions::right(label_width));
            d.fill_color("#000000").text(&format!("-{}", format_currency(*amount, currency)), amount_x, line_y, TextOptions::right(amount_width));
            line_y += 18.0;
        }
        d.font_size(11.0).font(Font::HelveticaBold).fill_color("#2c3e50");
        d.text("BALANCE DUE:", label_x - 20.0, line_y + 2.0, TextOptions::right(label_width + 20.0));
        d.text(&format_currency(balance, currency), amount_x, line_y + 2.0, TextOptions::right(amount_width));
        (start_y, line_y + 18.0)
    }

    fn add_notes(&mut self, notes: &str, y: f64) {
        self.doc.font_size(9.0).font(Font::Helvetica);
        let height = 15.0 + self.doc.height_of_string(notes, 500.0);
        // Keep short notes together with their heading; long ones may run onto the next page
        let start_y = self.ensure_space(y, height.min(120.0));
        let d = &mut self.doc;
        d.font_size(9.0).font(Font::HelveticaBold).fill_color("#2c3e50").text("NOTES", 50.0, start_y, TextOptions::default());
        d.font(Font::Helvetica).font_size(9.0).fill_color("#666666").text(notes, 50.0, start_y + 15.0, TextOptions::width(500.0));
    }

    /// The business's payment instructions in a shaded box (`drawPaymentDetails`).
    fn draw_payment_details(&mut self, y: f64) {
        let text = self.business.payment_details.trim().to_string();
        if text.is_empty() {
            return;
        }
        let (width, padding) = (500.0, 10.0);
        self.doc.font(Font::Helvetica).font_size(9.0);
        let text_height = self.doc.height_of_string(&text, width - padding * 2.0 - 4.0);
        let box_height = padding + 14.0 + text_height + padding;
        let mut y = y;
        if y + box_height > CONTENT_BOTTOM {
            y = self.new_page();
        }
        let d = &mut self.doc;
        d.shade(50.0, y, width, box_height, "#f4f6f8");
        d.rect(50.0, y, 4.0, box_height).fill("#2c3e50");
        d.font_size(9.0).font(Font::HelveticaBold).fill_color("#2c3e50").text("PAYMENT DETAILS", 50.0 + padding + 4.0, y + padding, TextOptions::default());
        d.font(Font::Helvetica).fill_color("#333333").text(&text, 50.0 + padding + 4.0, y + padding + 14.0, TextOptions::width(width - padding * 2.0 - 4.0));
    }

    /// Footer, plus page numbers when there's more than one page, on every page.
    fn add_footers(&mut self) {
        let count = self.doc.page_count();
        for i in 0..count {
            self.doc.switch_to_page(i);
            let d = &mut self.doc;
            d.stroke_color("#e0e0e0").line_width(1.0).move_to(50.0, 710.0).line_to(550.0, 710.0).stroke();
            d.font_size(8.0).font(Font::Helvetica).fill_color("#999999");
            d.text("Thank you for your business!", 50.0, 718.0, TextOptions::center(500.0).no_break());
            if count > 1 {
                d.text(&format!("Page {} of {count}", i + 1), 50.0, 730.0, TextOptions::center(500.0).no_break());
            }
        }
    }

    /// PAID / CREDITED / OVERDUE stamp, to the left of the totals block that starts at y.
    fn add_status_stamp(&mut self, data: &DocumentData, y: f64, payment: Option<PaymentStatus>) {
        let is_paid = data.status == "paid";
        let is_overdue = data.status == "overdue";
        // Settled entirely by credit notes, with nothing actually paid
        let p = payment.unwrap_or_default();
        let is_credited = is_paid && !(p.total_paid > 0.0) && p.total_credited > 0.0;
        if !is_paid && !is_overdue {
            return;
        }
        let (stamp_x, stamp_y, w, h) = (90.0, y + 5.0, 150.0, 60.0);
        let color = if is_credited { "#7c3aed" } else if is_paid { "#27ae60" } else { "#e74c3c" };
        let label = if is_credited { "CREDITED" } else if is_paid { "PAID" } else { "OVERDUE" };
        let (size, dy) = match label {
            "PAID" => (36.0, 15.0),
            "CREDITED" => (26.0, 19.0),
            _ => (30.0, 17.0),
        };
        let d = &mut self.doc;
        d.save();
        d.rotate(-15.0, (stamp_x + w / 2.0, stamp_y + h / 2.0));
        d.rounded_rect(stamp_x, stamp_y, w, h, 5.0).line_width(4.0).stroke_color(color).stroke();
        d.font_size(size).font(Font::HelveticaBold).fill_color(color).text(label, stamp_x, stamp_y + dy, TextOptions::center(w));
        d.restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_logo_means_no_image() {
        let data = DocumentData { number: "INV-0001".into(), date: "2026-11-30".into(), items: vec![Line::item("A", 1.0, 10.0)], ..Default::default() };
        let pdf = render(&Kind::Quote, &data, &Client::default(), &Business::default(), &HashMap::new());
        assert!(pdf.starts_with(b"%PDF-"));
        assert!(!pdf.windows(7).any(|w| w == b"/XObject"), "no image expected");
    }
}
