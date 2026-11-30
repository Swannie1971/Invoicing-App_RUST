//! Price check sheet: the products and services list with an empty "New cost" box per item,
//! to take to a supplier and write in price changes. Selling prices are left off on purpose,
//! since the sheet is shown to the supplier. No background or page border.
//! A line-by-line port of the original app's `src/services/PriceCheckGenerator.js`.

use chrono::NaiveDate;
use inv_core::dates::{clean_date_format, format_date};
use inv_core::money::format_currency;

use super::afm::Font;
use super::common::{Business, extra_lines_height};
use super::document::{Document, TextOptions};

const LEFT: f64 = 50.0;
const RIGHT: f64 = 562.0;
const BOTTOM: f64 = 735.0;

/// Column layout: (x, width).
mod col {
    pub const ITEM: (f64, f64) = (50.0, 262.0);
    pub const UNIT: (f64, f64) = (318.0, 50.0);
    pub const CURRENT: (f64, f64) = (372.0, 80.0);
    pub const NEW_COST: (f64, f64) = (462.0, 100.0);
}

/// One product or service on the sheet.
#[derive(Clone, Debug, Default)]
pub struct PriceItem {
    pub name: String,
    pub description: String,
    pub unit: String,
    /// What it costs the business now; None = unknown (printed as "-").
    pub cost: Option<f64>,
}

/// Draws the sheet. `today` is printed as the date.
pub fn render(items: &[PriceItem], business: &Business, today: NaiveDate) -> Vec<u8> {
    let today = format_date(today, clean_date_format(Some(&business.date_format)));
    let mut doc = Document::with_margin(40.0);
    let mut y = add_header(&mut doc, business, &today);
    y = add_supplier_box(&mut doc, y + 10.0);
    y = add_table_header(&mut doc, y + 18.0);

    let currency = if business.currency.is_empty() { "ZAR" } else { business.currency.as_str() };
    let text_width = col::ITEM.1 - 8.0;
    for (index, item) in items.iter().enumerate() {
        doc.font(Font::HelveticaBold).font_size(9.5);
        let name_height = doc.height_of_string(&item.name, text_width);
        doc.font(Font::Helvetica).font_size(8.0);
        let desc_height = if item.description.is_empty() { 0.0 } else { doc.height_of_string(&item.description, text_width) };
        let row_height = 30.0_f64.max(name_height + desc_height + 12.0);

        if y + row_height > BOTTOM {
            doc.add_page();
            y = add_table_header(&mut doc, 50.0);
        }
        if index % 2 == 0 {
            doc.rect(LEFT, y, RIGHT - LEFT, row_height).fill("#f6f7f9");
        }

        doc.font(Font::HelveticaBold).font_size(9.5).fill_color("#111111").text(&item.name, col::ITEM.0 + 4.0, y + 6.0, TextOptions::width(text_width));
        if !item.description.is_empty() {
            doc.font(Font::Helvetica).font_size(8.0).fill_color("#666666")
                .text(&item.description, col::ITEM.0 + 4.0, y + 6.0 + name_height + 1.0, TextOptions::width(text_width));
        }
        let cost = item.cost.map(|c| format_currency(c, currency)).unwrap_or_else(|| "-".into());
        doc.font(Font::Helvetica).font_size(9.5).fill_color("#333333").text(&item.unit, col::UNIT.0, y + 6.0, TextOptions::width(col::UNIT.1));
        doc.fill_color("#111111").text(&cost, col::CURRENT.0, y + 6.0, TextOptions::right(col::CURRENT.1));

        // The empty box to write the new price in
        doc.rect(col::NEW_COST.0, y + 4.0, col::NEW_COST.1, row_height - 8.0).line_width(0.8).stroke_color("#9aa3af").stroke();
        y += row_height;
    }

    doc.move_to(LEFT, y).line_to(RIGHT, y).line_width(0.8).stroke_color("#cccccc").stroke();
    let n = items.len();
    doc.font(Font::Helvetica).font_size(8.0).fill_color("#888888").text(
        &format!("{n} item{}. Leave \"New cost\" empty if the price is unchanged.", if n == 1 { "" } else { "s" }),
        LEFT,
        y + 8.0,
        TextOptions::width(RIGHT - LEFT),
    );

    add_footers(&mut doc, business);
    doc.finish()
}

/// Business name and logo on the left, the title and date on the right. Returns the y below.
fn add_header(doc: &mut Document, business: &Business, today: &str) -> f64 {
    let mut text_x = LEFT;
    if let Some(Ok(image)) = business.logo.as_deref().map(|bytes| doc.open_image(bytes)) {
        doc.image_width(image, LEFT, 40.0, 60.0);
        text_x = LEFT + 72.0;
    }
    let name = if business.name.is_empty() { "Your Business" } else { business.name.as_str() };
    doc.font(Font::HelveticaBold).font_size(15.0).fill_color("#111111");
    // A name that wraps pushes the contact line down (the original let them overlap)
    let contact_y = 64.0 + extra_lines_height(doc, name, 250.0);
    doc.text(name, text_x, 44.0, TextOptions::width(250.0));
    let contact: Vec<&str> = [business.phone.as_str(), business.email.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
    doc.font(Font::Helvetica).font_size(8.5).fill_color("#666666").text(&contact.join("  \u{b7}  "), text_x, contact_y, TextOptions::width(250.0));
    let shift = (doc.y + 8.0 - 105.0).max(0.0);

    doc.font(Font::HelveticaBold).font_size(20.0).fill_color("#2c3e50").text("PRICE CHECK", 330.0, 40.0, TextOptions::right(RIGHT - 330.0));
    doc.font(Font::Helvetica).font_size(9.0).fill_color("#444444").text(&format!("Printed {today}"), 330.0, 66.0, TextOptions::right(RIGHT - 330.0));

    doc.move_to(LEFT, 105.0 + shift).line_to(RIGHT, 105.0 + shift).line_width(1.0).stroke_color("#dddddd").stroke();
    110.0 + shift
}

/// Lines to fill in at the supplier.
fn add_supplier_box(doc: &mut Document, y: f64) -> f64 {
    doc.font(Font::Helvetica).font_size(9.5).fill_color("#333333");
    let mut line = |label: &str, x: f64, width: f64, line_y: f64| {
        doc.text(label, x, line_y, TextOptions::default());
        let start = x + doc.width_of_string(label) + 6.0;
        doc.move_to(start, line_y + 11.0).line_to(x + width, line_y + 11.0).line_width(0.6).stroke_color("#999999").stroke();
    };
    line("Supplier:", LEFT, 300.0, y + 6.0);
    line("Date confirmed:", 370.0, RIGHT - 370.0, y + 6.0);
    line("Confirmed by:", LEFT, 300.0, y + 30.0);
    line("Signature:", 370.0, RIGHT - 370.0, y + 30.0);
    y + 48.0
}

fn add_table_header(doc: &mut Document, y: f64) -> f64 {
    doc.rect(LEFT, y, RIGHT - LEFT, 22.0).fill("#2c3e50");
    doc.font(Font::HelveticaBold).font_size(9.0).fill_color("#ffffff");
    doc.text("ITEM", col::ITEM.0 + 4.0, y + 7.0, TextOptions::default());
    doc.text("UNIT", col::UNIT.0, y + 7.0, TextOptions::width(col::UNIT.1));
    doc.text("CURRENT COST", col::CURRENT.0 - 10.0, y + 7.0, TextOptions::right(col::CURRENT.1 + 10.0));
    doc.text("NEW COST", col::NEW_COST.0, y + 7.0, TextOptions::center(col::NEW_COST.1));
    y + 22.0
}

fn add_footers(doc: &mut Document, business: &Business) {
    let count = doc.page_count();
    // The footer sits in the bottom margin
    doc.bottom_margin = 0.0;
    for i in 0..count {
        doc.switch_to_page(i);
        doc.font(Font::Helvetica).font_size(8.0).fill_color("#999999").text(
            &format!("{}  \u{b7}  Price check  \u{b7}  Page {} of {count}", business.name, i + 1),
            LEFT,
            752.0,
            TextOptions::center(RIGHT - LEFT).no_break(),
        );
    }
}
