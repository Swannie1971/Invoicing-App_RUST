//! Client statement PDF: a summary (invoiced, paid, credited, balance due), then every
//! invoice, payment and credit note in date order with a running balance, then the payment
//! details. A line-by-line port of the original app's `src/services/StatementGenerator.js`.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use inv_core::money::{format_currency, js_round};

use super::afm::Font;
use super::common::{Base, Business, Client, extra_lines_height};
use super::document::TextOptions;

/// Lowest point table rows may reach; the footer sits below this.
const CONTENT_BOTTOM: f64 = 695.0;

/// A sent invoice on the statement (drafts are left out by the caller).
#[derive(Clone, Debug, Default)]
pub struct StatementInvoice {
    pub id: String,
    pub number: String,
    pub date: String,
    pub due_date: String,
    pub status: String,
    pub total: f64,
    pub currency: String,
}

#[derive(Clone, Debug, Default)]
pub struct StatementPayment {
    pub invoice_id: String,
    /// The invoice's number, if the payment row carries it.
    pub invoice_number: Option<String>,
    pub payment_date: String,
    /// bank_transfer, cash, check, credit_card or other
    pub method: String,
    pub reference: String,
    pub amount: f64,
}

#[derive(Clone, Debug, Default)]
pub struct StatementCreditNote {
    pub invoice_id: String,
    pub number: String,
    pub invoice_number: Option<String>,
    pub date: String,
    pub total: f64,
}

pub fn payment_method_label(method: &str) -> &str {
    match method {
        "bank_transfer" => "Bank Transfer",
        "cash" => "Cash",
        "check" => "Check",
        "credit_card" => "Credit Card",
        "other" => "Other",
        other => other,
    }
}

/// Column layout of the account activity table: (x, width).
mod col {
    pub const DATE: (f64, f64) = (50.0, 62.0);
    pub const REFERENCE: (f64, f64) = (114.0, 70.0);
    pub const DETAILS: (f64, f64) = (186.0, 136.0);
    pub const CHARGES: (f64, f64) = (324.0, 66.0);
    pub const CREDITS: (f64, f64) = (394.0, 80.0);
    pub const BALANCE: (f64, f64) = (478.0, 70.0);
}

struct Entry {
    order: u8,
    date: String,
    reference: String,
    details: String,
    charge: f64,
    credit: f64,
}

/// JavaScript `a.localeCompare(b)` for references such as invoice numbers: letters compare
/// ignoring case first, as the locale-aware compare does for these simple strings.
fn locale_compare(a: &str, b: &str) -> Ordering {
    a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| b.cmp(a))
}

/// Draws the statement. `today` is printed as the statement date.
pub fn render(
    client: &Client,
    invoices: &[StatementInvoice],
    payments: &[StatementPayment],
    credit_notes: &[StatementCreditNote],
    business: &Business,
    today: NaiveDate,
) -> Vec<u8> {
    let mut base = Base::new(business);
    let today = base.format_date(&inv_core::dates::iso(today));
    base.add_page_border();
    let shift = base.add_header();
    let client_bottom = add_client_info(&mut base, client, &today, shift);

    // Only payments and credit notes for the invoices shown (drafts are left out)
    let ids: HashSet<&str> = invoices.iter().map(|i| i.id.as_str()).collect();
    let payments: Vec<&StatementPayment> = payments.iter().filter(|p| ids.contains(p.invoice_id.as_str())).collect();
    let credit_notes: Vec<&StatementCreditNote> = credit_notes.iter().filter(|n| ids.contains(n.invoice_id.as_str())).collect();

    let currency = invoices.first().map(|i| i.currency.as_str()).filter(|c| !c.is_empty()).unwrap_or("ZAR");
    let total_invoiced = invoices.iter().fold(0.0, |s, i| s + i.total);
    let total_paid = payments.iter().fold(0.0, |s, p| s + p.amount);
    let total_credited = credit_notes.iter().fold(0.0, |s, n| s + n.total);
    let balance = total_invoiced - total_paid - total_credited;

    // The original puts the summary at 240; it moves down if the details above run longer.
    let summary_top = 240.0_f64.max(client_bottom + 20.0);
    let summary_bottom = add_summary(&mut base, summary_top, total_invoiced, total_paid, total_credited, balance, currency);
    let activity_bottom = add_activity_table(&mut base, invoices, &payments, &credit_notes, currency, summary_bottom + 25.0);
    base.draw_payment_details(activity_bottom + 25.0, 690.0);
    add_footer(&mut base, &today);
    base.doc.finish()
}

/// Returns the y below the client details. `shift`: how far the header grew.
fn add_client_info(base: &mut Base, client: &Client, today: &str, shift: f64) -> f64 {
    let d = &mut base.doc;
    d.font_size(28.0).font(Font::HelveticaBold).fill_color("#2c3e50").text("STATEMENT", 350.0, 45.0, TextOptions::right(200.0));

    let (box_top, box_left) = (85.0, 380.0);
    d.font_size(9.0).font(Font::HelveticaBold).fill_color("#000000").text("Statement Date:", box_left, box_top, TextOptions::default());
    d.font(Font::Helvetica).fill_color("#666666").text(today, box_left + 85.0, box_top, TextOptions::default());

    let top = 150.0 + shift;
    d.font_size(10.0).font(Font::HelveticaBold).fill_color("#2c3e50").text("STATEMENT FOR", 50.0, top, TextOptions::default());
    d.font(Font::Helvetica).font_size(10.0).fill_color("#000000").text(&client.name, 50.0, top + 20.0, TextOptions::default());

    let mut y = top + 33.0;
    if !client.company.is_empty() {
        d.font_size(9.0).fill_color("#666666").text(&client.company, 50.0, y, TextOptions::default());
        y += 13.0;
    }
    // A multi-line address pushes the email down (the original let them overlap)
    if !client.address.is_empty() {
        d.font_size(9.0).fill_color("#666666").text(&client.address, 50.0, y, TextOptions::default());
        y += 13.0 + extra_lines_height(d, &client.address, 512.0);
    }
    d.font_size(9.0).fill_color("#666666").text(&client.email, 50.0, y, TextOptions::default());
    d.y
}

/// Returns the y just below the summary box.
fn add_summary(base: &mut Base, top: f64, invoiced: f64, paid: f64, credited: f64, balance: f64, currency: &str) -> f64 {
    let extra = if credited > 0.0 { 20.0 } else { 0.0 };
    let d = &mut base.doc;
    d.font_size(12.0).font(Font::HelveticaBold).fill_color("#2c3e50").text("ACCOUNT SUMMARY", 50.0, top, TextOptions::default());
    d.shade(50.0, top + 20.0, 500.0, 70.0 + extra, "#f8f9fa");

    let y = top + 35.0;
    let amount = TextOptions::right(90.0);
    d.font_size(10.0).font(Font::Helvetica).fill_color("#666666").text("Total Invoiced:", 70.0, y, TextOptions::default());
    d.fill_color("#000000").text(&format_currency(invoiced, currency), 450.0, y, amount);
    d.fill_color("#666666").text("Total Paid:", 70.0, y + 20.0, TextOptions::default());
    d.fill_color("#000000").text(&format_currency(paid, currency), 450.0, y + 20.0, amount);
    if credited > 0.0 {
        d.fill_color("#666666").text("Total Credited:", 70.0, y + 40.0, TextOptions::default());
        d.fill_color("#000000").text(&format_currency(credited, currency), 450.0, y + 40.0, amount);
    }
    d.font_size(11.0).font(Font::HelveticaBold).fill_color("#2c3e50").text("Balance Due:", 70.0, y + 45.0 + extra, TextOptions::default());
    d.fill_color(if balance > 0.004 { "#dc3545" } else { "#28a745" })
        .text(&format_currency(balance.max(0.0), currency), 450.0, y + 45.0 + extra, amount);
    top + 90.0 + extra
}

fn add_activity_header(base: &mut Base, y: f64) -> f64 {
    let d = &mut base.doc;
    d.font_size(9.0).font(Font::HelveticaBold).fill_color("#000000");
    d.text("Date", col::DATE.0, y, TextOptions::width(col::DATE.1));
    d.text("Reference", col::REFERENCE.0, y, TextOptions::width(col::REFERENCE.1));
    d.text("Details", col::DETAILS.0, y, TextOptions::width(col::DETAILS.1));
    d.text("Charges", col::CHARGES.0, y, TextOptions::right(col::CHARGES.1));
    d.text("Paid / credited", col::CREDITS.0, y, TextOptions::right(col::CREDITS.1));
    d.text("Balance", col::BALANCE.0, y, TextOptions::right(col::BALANCE.1));
    d.stroke_color("#2c3e50").line_width(1.0).move_to(50.0, y + 15.0).line_to(550.0, y + 15.0).stroke();
    y + 25.0
}

fn activity_page(base: &mut Base) -> f64 {
    base.doc.add_page();
    base.add_page_border();
    add_activity_header(base, 60.0)
}

/// One table, oldest first: invoices add to the balance, payments and credit notes take it
/// off. Returns the y just below the table.
fn add_activity_table(
    base: &mut Base,
    invoices: &[StatementInvoice],
    payments: &[&StatementPayment],
    credit_notes: &[&StatementCreditNote],
    currency: &str,
    top: f64,
) -> f64 {
    let day = |v: &str| v.chars().take(10).collect::<String>();
    let numbers: HashMap<&str, &str> = invoices.iter().map(|i| (i.id.as_str(), i.number.as_str())).collect();
    // Invoices settled by credit notes alone are described as credited rather than paid
    let paid_ids: HashSet<&str> = payments.iter().map(|p| p.invoice_id.as_str()).collect();
    let credited_ids: HashSet<&str> =
        credit_notes.iter().map(|n| n.invoice_id.as_str()).filter(|id| !paid_ids.contains(id)).collect();
    let status_text = |i: &StatementInvoice| -> String {
        if i.status == "paid" && credited_ids.contains(i.id.as_str()) { "credited".into() } else { i.status.clone() }
    };

    // On the same day: the invoice first, then credit notes, then payments
    let mut entries: Vec<Entry> = Vec::new();
    for i in invoices {
        entries.push(Entry {
            order: 0,
            date: day(&i.date),
            reference: i.number.clone(),
            details: format!("Invoice, due {} ({})", base.format_date(&i.due_date), status_text(i)),
            charge: i.total,
            credit: 0.0,
        });
    }
    for n in credit_notes {
        let for_invoice = n.invoice_number.clone().filter(|s| !s.is_empty())
            .or_else(|| numbers.get(n.invoice_id.as_str()).map(|s| s.to_string()).filter(|s| !s.is_empty()))
            .unwrap_or_else(|| "invoice".into());
        entries.push(Entry {
            order: 1,
            date: day(&n.date),
            reference: n.number.clone(),
            details: format!("Credit note for {for_invoice}"),
            charge: 0.0,
            credit: n.total,
        });
    }
    for p in payments {
        let reference = p.invoice_number.clone().filter(|s| !s.is_empty())
            .or_else(|| numbers.get(p.invoice_id.as_str()).map(|s| s.to_string()))
            .unwrap_or_default();
        let r = if p.reference.is_empty() { String::new() } else { format!(" (ref {})", p.reference) };
        entries.push(Entry {
            order: 2,
            date: day(&p.payment_date),
            reference,
            details: format!("Payment, {}{r}", payment_method_label(&p.method)),
            charge: 0.0,
            credit: p.amount,
        });
    }
    entries.sort_by(|a, b| a.date.cmp(&b.date).then(a.order.cmp(&b.order)).then_with(|| locale_compare(&a.reference, &b.reference)));

    let mut y = top;
    if y + 60.0 > CONTENT_BOTTOM {
        base.doc.add_page();
        base.add_page_border();
        y = 60.0;
    }
    base.doc.font_size(12.0).font(Font::HelveticaBold).fill_color("#2c3e50").text("ACCOUNT ACTIVITY", 50.0, y, TextOptions::default());
    y = add_activity_header(base, y + 25.0);

    let mut balance = 0.0;
    for (index, e) in entries.iter().enumerate() {
        balance = js_round((balance + e.charge - e.credit) * 100.0) / 100.0;
        base.doc.font_size(9.0).font(Font::Helvetica);
        let row_height = 18.0_f64.max(base.doc.height_of_string(&e.details, col::DETAILS.1) + 6.0);
        if y + row_height > CONTENT_BOTTOM {
            y = activity_page(base);
        }
        if index % 2 == 0 {
            base.doc.shade(50.0, y - 5.0, 500.0, row_height, "#f8f9fa");
        }
        let date = base.format_date(&e.date);
        let d = &mut base.doc;
        d.font_size(9.0).font(Font::Helvetica).fill_color("#000000");
        d.text(&date, col::DATE.0, y, TextOptions::width(col::DATE.1));
        d.text(&e.reference, col::REFERENCE.0, y, TextOptions::width(col::REFERENCE.1));
        d.fill_color("#555555").text(&e.details, col::DETAILS.0, y, TextOptions::width(col::DETAILS.1));
        let charge = if e.charge != 0.0 { format_currency(e.charge, currency) } else { String::new() };
        d.fill_color("#000000").text(&charge, col::CHARGES.0, y, TextOptions::right(col::CHARGES.1));
        let credit = if e.credit != 0.0 { format_currency(e.credit, currency) } else { String::new() };
        d.fill_color("#28a745").text(&credit, col::CREDITS.0, y, TextOptions::right(col::CREDITS.1));
        d.fill_color("#000000").text(&format_currency(balance, currency), col::BALANCE.0, y, TextOptions::right(col::BALANCE.1));
        y += row_height;
    }

    // Closing balance
    if y + 28.0 > CONTENT_BOTTOM {
        y = activity_page(base);
    }
    let d = &mut base.doc;
    d.stroke_color("#2c3e50").line_width(1.0).move_to(50.0, y).line_to(550.0, y).stroke();
    d.font_size(10.0).font(Font::HelveticaBold).fill_color("#2c3e50").text("Balance due", col::DETAILS.0, y + 8.0, TextOptions::width(col::DETAILS.1));
    d.fill_color(if balance > 0.004 { "#dc3545" } else { "#28a745" })
        .text(&format_currency(balance.max(0.0), currency), col::BALANCE.0 - 30.0, y + 8.0, TextOptions::right(col::BALANCE.1 + 30.0));
    y + 26.0
}

fn add_footer(base: &mut Base, today: &str) {
    let name = if base.business.name.is_empty() { "Your Business" } else { base.business.name.as_str() };
    let footer = format!("Generated on {today} | {name}");
    let count = base.doc.page_count();
    for i in 0..count {
        base.doc.switch_to_page(i);
        let d = &mut base.doc;
        d.stroke_color("#e0e0e0").line_width(1.0).move_to(50.0, 710.0).line_to(550.0, 710.0).stroke();
        d.font_size(8.0).font(Font::Helvetica).fill_color("#999999").text(&footer, 50.0, 718.0, TextOptions::center(500.0).no_break());
        if count > 1 {
            d.text(&format!("Page {} of {count}", i + 1), 50.0, 730.0, TextOptions::center(500.0).no_break());
        }
    }
}
