//! Line items, shared by invoices, quotes, recurring invoices and credit notes.
//!
//! A line is either a normal item (quantity x rate) or a discount. A discount is a percentage
//! of the normal lines or a fixed amount, stored as a negative amount (quantity 1,
//! rate = amount) so totals, PDFs and statements just add lines up.
//! Reference: `src/lineItems.js` (`normaliseItems`) and the form code in `public/app.js`
//! (`itemLines`, `readItems`, `calculateInvoiceTotal`, `updateProfitSummary`).

use crate::money::{fixed_2, js_round, round_cents};

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub description: String,
    pub quantity: f64,
    pub rate: f64,
    pub amount: f64,
    pub service_id: Option<String>,
    /// Whether tax applies to the line (used when tax is switched on). Defaults to true.
    pub taxable: bool,
    pub is_discount: bool,
    /// For a percentage discount, the percentage (0-100); None for a fixed discount.
    pub discount_percent: Option<f64>,
    /// Optional unit for the quantity (each, hr, ft, ...); never set on discounts.
    pub unit: Option<String>,
    /// What one unit cost the business, copied from the service when the line was added, for
    /// profit. Internal only, never shown on documents. None = unknown.
    pub cost: Option<f64>,
}

impl Default for Line {
    fn default() -> Self {
        Self {
            description: String::new(),
            quantity: 0.0,
            rate: 0.0,
            amount: 0.0,
            service_id: None,
            taxable: true,
            is_discount: false,
            discount_percent: None,
            unit: None,
            cost: None,
        }
    }
}

impl Line {
    /// A normal line: quantity x rate.
    pub fn item(description: &str, quantity: f64, rate: f64) -> Self {
        Self { description: description.into(), quantity, rate, amount: quantity * rate, ..Default::default() }
    }

    /// A percentage discount on the normal lines (amount worked out by `normalise_items`).
    pub fn percent_discount(description: &str, percent: f64) -> Self {
        Self { description: description.into(), quantity: 1.0, is_discount: true, discount_percent: Some(percent), ..Default::default() }
    }

    /// A fixed discount (the sign of `amount` is ignored; it is always taken off).
    pub fn fixed_discount(description: &str, amount: f64) -> Self {
        Self { description: description.into(), quantity: 1.0, rate: amount, is_discount: true, ..Default::default() }
    }
}

/// Unit text: trimmed, at most 20 characters, blank = None.
pub fn clean_unit(unit: Option<&str>) -> Option<String> {
    let unit: String = unit.unwrap_or("").trim().chars().take(20).collect();
    // JS trims before slicing only, so a unit cut at 20 characters can end in a space.
    if unit.is_empty() { None } else { Some(unit) }
}

/// Cost: a finite number of 0 or more, otherwise None (unknown).
pub fn clean_cost(cost: Option<f64>) -> Option<f64> {
    cost.filter(|c| c.is_finite() && *c >= 0.0)
}

fn clamp_percent(p: f64) -> f64 {
    if p.is_nan() { 0.0 } else { p.clamp(0.0, 100.0) }
}

fn finite_or_zero(x: f64) -> f64 {
    if x.is_finite() { x } else { 0.0 }
}

/// Works out each line's amount the same way the forms do: normal lines are quantity x rate,
/// discounts are taken off the normal lines' total. The server runs this on every save.
pub fn normalise_items(items: &[Line]) -> Vec<Line> {
    let goods_total: f64 = items
        .iter()
        .filter(|i| !i.is_discount)
        .fold(0.0, |sum, i| sum + finite_or_zero(i.quantity) * finite_or_zero(i.rate));

    items
        .iter()
        .map(|item| {
            if item.is_discount {
                let percent = item.discount_percent.map(clamp_percent);
                let amount = match percent {
                    Some(p) => -round_cents(goods_total * p / 100.0),
                    None => -round_cents(finite_or_zero(item.rate).abs()),
                };
                let description = item.description.trim();
                Line {
                    description: if description.is_empty() { "Discount".into() } else { description.into() },
                    quantity: 1.0,
                    rate: amount,
                    amount,
                    service_id: None,
                    taxable: item.taxable,
                    is_discount: true,
                    discount_percent: percent,
                    unit: None,
                    cost: None,
                }
            } else {
                let quantity = finite_or_zero(item.quantity);
                let rate = finite_or_zero(item.rate);
                Line {
                    description: item.description.clone(),
                    quantity,
                    rate,
                    amount: quantity * rate,
                    service_id: item.service_id.clone().filter(|s| !s.is_empty()),
                    taxable: item.taxable,
                    is_discount: false,
                    discount_percent: None,
                    unit: clean_unit(item.unit.as_deref()),
                    cost: clean_cost(item.cost),
                }
            }
        })
        .collect()
}

/// Sum of all line amounts (discounts included), not rounded.
pub fn subtotal(lines: &[Line]) -> f64 {
    lines.iter().fold(0.0, |sum, l| sum + l.amount)
}

/// The part of the subtotal that tax applies to.
pub fn taxable_subtotal(lines: &[Line]) -> f64 {
    lines.iter().filter(|l| l.taxable).fold(0.0, |sum, l| sum + l.amount)
}

/// The tax the invoice, quote and recurring forms fill in when tax is switched on:
/// `tax_rate`% of the taxed lines, rounded the way `toFixed(2)` does.
pub fn auto_tax(lines: &[Line], tax_rate: f64) -> f64 {
    fixed_2(taxable_subtotal(lines) * tax_rate / 100.0)
}

/// A document's totals as the reference stores them: subtotal = sum of the lines and
/// total = subtotal + tax, neither rounded (`Invoice.calculateTotals`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Totals {
    pub subtotal: f64,
    pub tax: f64,
    pub total: f64,
}

pub fn totals(lines: &[Line], tax: f64) -> Totals {
    let subtotal = subtotal(lines);
    let tax = finite_or_zero(tax);
    Totals { subtotal, tax, total: subtotal + tax }
}

/// The checks the forms make before saving lines. Blank rows are dropped by the screen
/// before this is called.
pub fn check_lines(lines: &[Line]) -> Result<(), &'static str> {
    if lines.iter().any(|l| !l.is_discount && l.description.trim().is_empty()) {
        return Err("Each line with a price needs a description");
    }
    if !lines.iter().any(|l| !l.is_discount) {
        return Err("Add at least one item");
    }
    if subtotal(lines) < 0.0 {
        return Err("The discounts are more than the items add up to");
    }
    Ok(())
}

/// Cost, profit and margin of a form's lines, before tax ("Show costs").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profit {
    pub cost: f64,
    pub profit: f64,
    /// Percentage with one decimal; None when there are no sales.
    pub margin: Option<f64>,
    /// Normal lines with no cost, which count as costing nothing.
    pub missing_costs: usize,
}

/// None when there are no normal lines.
pub fn profit(lines: &[Line]) -> Option<Profit> {
    let sales = subtotal(lines);
    let items: Vec<&Line> = lines.iter().filter(|l| !l.is_discount).collect();
    if items.is_empty() {
        return None;
    }
    let cost = items.iter().fold(0.0, |sum, l| sum + l.cost.unwrap_or(0.0) * l.quantity);
    let missing_costs = items.iter().filter(|l| l.cost.is_none()).count();
    let profit = sales - cost;
    let margin = (sales > 0.0).then(|| js_round(profit / sales * 1000.0) / 10.0);
    Some(Profit { cost, profit, margin, missing_costs })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_lines_are_quantity_times_rate() {
        let lines = normalise_items(&[Line::item("Camera", 3.0, 149.99), Line::item("Labour", 1.5, 33.33)]);
        assert_eq!(lines[0].amount, 3.0 * 149.99);
        assert_eq!(lines[1].amount, 1.5 * 33.33); // not rounded, like the reference
        assert_eq!(lines[1].unit, None);
    }

    #[test]
    fn percent_discount_is_taken_off_the_goods() {
        let lines = normalise_items(&[
            Line::item("A", 2.0, 100.0),
            Line::item("B", 1.0, 50.0),
            Line::percent_discount("  ", 10.0),
        ]);
        let d = &lines[2];
        assert_eq!(d.amount, -25.0);
        assert_eq!(d.rate, -25.0);
        assert_eq!(d.description, "Discount");
        assert_eq!(d.discount_percent, Some(10.0));
        assert_eq!(subtotal(&lines), 225.0);
    }

    #[test]
    fn discount_rounding_and_clamping() {
        // 33.33% of 99.99 = 33.326667 -> 33.33
        let lines = normalise_items(&[Line::item("A", 1.0, 99.99), Line::percent_discount("x", 33.33)]);
        assert_eq!(lines[1].amount, -33.33);
        let lines = normalise_items(&[Line::item("A", 1.0, 80.0), Line::percent_discount("x", 150.0)]);
        assert_eq!(lines[1].discount_percent, Some(100.0));
        assert_eq!(lines[1].amount, -80.0);
    }

    #[test]
    fn fixed_discount_is_always_negative() {
        for rate in [20.0, -20.0] {
            let lines = normalise_items(&[Line::item("A", 1.0, 100.0), Line::fixed_discount("Loyalty", rate)]);
            assert_eq!(lines[1].amount, -20.0);
            assert_eq!(lines[1].discount_percent, None);
        }
    }

    #[test]
    fn units_and_costs_are_cleaned() {
        let mut a = Line::item("A", 1.0, 1.0);
        a.unit = Some("   hr  ".into());
        a.cost = Some(-5.0);
        let mut b = Line::item("B", 1.0, 1.0);
        b.unit = Some("abcdefghijklmnopqrstuvwxyz".into());
        b.cost = Some(12.5);
        let mut d = Line::fixed_discount("D", 1.0);
        d.unit = Some("each".into());
        d.cost = Some(3.0);
        let lines = normalise_items(&[a, b, d]);
        assert_eq!(lines[0].unit.as_deref(), Some("hr"));
        assert_eq!(lines[0].cost, None);
        assert_eq!(lines[1].unit.as_deref(), Some("abcdefghijklmnopqrst"));
        assert_eq!(lines[1].cost, Some(12.5));
        assert_eq!(lines[2].unit, None);
        assert_eq!(lines[2].cost, None);
    }

    #[test]
    fn tax_is_on_ticked_lines_only() {
        let mut labour = Line::item("Labour", 2.0, 100.0);
        labour.taxable = false;
        let lines = normalise_items(&[Line::item("Camera", 1.0, 200.0), labour]);
        assert_eq!(taxable_subtotal(&lines), 200.0);
        assert_eq!(auto_tax(&lines, 15.0), 30.0);
        let t = totals(&lines, auto_tax(&lines, 15.0));
        assert_eq!((t.subtotal, t.tax, t.total), (400.0, 30.0, 430.0));
    }

    #[test]
    fn auto_tax_rounds_like_to_fixed() {
        // 0.83 * 15% = 0.1245 -> "0.12"; 8.25% of 10.50 = 0.86625 -> "0.87"
        assert_eq!(auto_tax(&[Line::item("x", 1.0, 0.83)], 15.0), 0.12);
        assert_eq!(auto_tax(&[Line::item("x", 1.0, 10.5)], 8.25), 0.87);
    }

    #[test]
    fn form_checks() {
        assert_eq!(check_lines(&[Line::fixed_discount("d", 1.0)]), Err("Add at least one item"));
        assert_eq!(check_lines(&[Line::item(" ", 1.0, 1.0)]), Err("Each line with a price needs a description"));
        let over = normalise_items(&[Line::item("a", 1.0, 10.0), Line::fixed_discount("d", 20.0)]);
        assert_eq!(check_lines(&over), Err("The discounts are more than the items add up to"));
        assert_eq!(check_lines(&[Line::item("a", 1.0, 10.0)]), Ok(()));
    }

    #[test]
    fn profit_and_margin() {
        let mut a = Line::item("A", 2.0, 100.0);
        a.cost = Some(60.0);
        let b = Line::item("B", 1.0, 50.0);
        let lines = normalise_items(&[a, b, Line::fixed_discount("d", 10.0)]);
        let p = profit(&lines).unwrap();
        assert_eq!(p.cost, 120.0);
        assert_eq!(p.profit, 120.0);
        assert_eq!(p.margin, Some(50.0));
        assert_eq!(p.missing_costs, 1);
        assert_eq!(profit(&[Line::fixed_discount("d", 1.0)]), None);
    }
}
