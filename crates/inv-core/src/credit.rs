//! Credit notes: they reduce what's owed on an invoice. "Full invoice" credits everything
//! not yet credited; "Part" credits chosen lines. Never more than is left to credit.
//! Reference: `src/server.js` (`creditableAmount`, `fullCreditLines`, `POST /api/credit-notes`)
//! and `public/app.js` (`calculateCreditTotal`).

use crate::invoices::InvoiceStatus;
use crate::lines::{Line, normalise_items, subtotal, taxable_subtotal};
use crate::money::{fixed_2, round_cents, to_fixed_2};

/// The invoice figures a credit note works from.
#[derive(Clone, Debug)]
pub struct CreditedInvoice<'a> {
    pub number: &'a str,
    pub status: InvoiceStatus,
    pub items: &'a [Line],
    pub subtotal: f64,
    pub tax: f64,
    pub total: f64,
    /// Sum of the totals of the credit notes already issued on it.
    pub already_credited: f64,
}

/// The most that can still be credited on an invoice.
pub fn creditable_amount(total: f64, already_credited: f64) -> f64 {
    round_cents(total - already_credited).max(0.0)
}

#[derive(Clone, Debug, PartialEq)]
pub struct CreditPlan {
    pub lines: Vec<Line>,
    pub subtotal: f64,
    pub tax: f64,
    pub total: f64,
}

/// "Full invoice": with no earlier credit notes, the invoice's own lines and tax; otherwise one
/// line for what's left, split into amount and tax in the invoice's proportions.
pub fn full_credit(inv: &CreditedInvoice) -> CreditPlan {
    let already = round_cents(inv.already_credited);
    let (lines, subtotal, tax) = if already <= 0.0 {
        (normalise_items(inv.items), round_cents(inv.subtotal), round_cents(inv.tax))
    } else {
        let total = creditable_amount(inv.total, inv.already_credited);
        let tax = if inv.total > 0.0 { round_cents(total * inv.tax / inv.total) } else { 0.0 };
        let subtotal = round_cents(total - tax);
        let line = Line {
            description: format!("Balance of invoice {}", inv.number),
            quantity: 1.0,
            rate: subtotal,
            amount: subtotal,
            ..Default::default()
        };
        (vec![line], subtotal, tax)
    };
    CreditPlan { lines, subtotal, tax, total: round_cents(subtotal + tax) }
}

/// Whether the credit form shows a tax row: the invoice had tax, or tax is switched on.
pub fn credit_has_tax(invoice_tax: f64, tax_enabled: bool) -> bool {
    invoice_tax > 0.0 || tax_enabled
}

/// The tax the "Part" form fills in: at the tax rate on taxed lines when tax is on, otherwise
/// in proportion to the invoice's tax. Rounding can leave the total a cent or two over what's
/// left; that is taken off the tax.
pub fn part_credit_auto_tax(lines: &[Line], tax_enabled: bool, tax_rate: f64, inv: &CreditedInvoice) -> f64 {
    if !credit_has_tax(inv.tax, tax_enabled) {
        return 0.0;
    }
    let sub = subtotal(lines);
    let mut tax = if tax_enabled {
        round_cents(taxable_subtotal(lines) * tax_rate / 100.0)
    } else if inv.subtotal > 0.0 {
        round_cents(inv.tax * sub / inv.subtotal)
    } else {
        0.0
    };
    let available = round_cents(inv.total - inv.already_credited);
    let excess = round_cents(sub + tax - available);
    if excess > 0.0 && excess <= 0.02 {
        tax = round_cents(tax - excess).max(0.0);
    }
    tax
}

/// "Part": the chosen lines and the tax from the form, as the server saves them.
pub fn part_credit(items: &[Line], form_tax: f64) -> CreditPlan {
    let lines = normalise_items(items);
    let subtotal = round_cents(subtotal(&lines));
    // The form shows tax.toFixed(2); the server reads it back and rounds it again.
    let tax = round_cents(fixed_2(form_tax));
    CreditPlan { lines, subtotal, tax, total: round_cents(subtotal + tax) }
}

/// The first checks, made before the lines are looked at: the invoice must have been sent,
/// and there must be a reason.
pub fn check_invoice_and_reason(status: InvoiceStatus, reason: &str) -> Result<(), String> {
    if status == InvoiceStatus::Draft {
        return Err("Draft invoices haven't been sent yet. Edit or delete the invoice instead.".into());
    }
    if reason.trim().is_empty() {
        return Err("Give a reason for the credit note".into());
    }
    Ok(())
}

/// The checks before a credit note is saved.
pub fn check_credit(inv: &CreditedInvoice, reason: &str, plan: &CreditPlan) -> Result<(), String> {
    check_invoice_and_reason(inv.status, reason)?;
    if plan.total <= 0.0 {
        return Err("The credit note total must be more than zero".into());
    }
    let available = creditable_amount(inv.total, inv.already_credited);
    if plan.total > available + 0.004 {
        return Err(format!(
            "That's more than can be credited on invoice {} ({} left after earlier credit notes)",
            inv.number,
            to_fixed_2(available)
        ));
    }
    Ok(())
}

/// Part credits need at least one line.
pub fn check_part_lines(items: &[Line]) -> Result<(), &'static str> {
    if items.is_empty() { Err("Add the lines to credit, or credit the full invoice") } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invoice(items: &[Line], tax: f64, already: f64) -> CreditedInvoice<'_> {
        let sub = subtotal(items);
        CreditedInvoice {
            number: "INV-0001",
            status: InvoiceStatus::Sent,
            items,
            subtotal: sub,
            tax,
            total: sub + tax,
            already_credited: already,
        }
    }

    #[test]
    fn full_credit_repeats_the_invoice() {
        let items = normalise_items(&[Line::item("A", 2.0, 100.0), Line::percent_discount("d", 10.0)]);
        let inv = invoice(&items, 27.0, 0.0);
        let plan = full_credit(&inv);
        assert_eq!(plan.lines.len(), 2);
        assert_eq!((plan.subtotal, plan.tax, plan.total), (180.0, 27.0, 207.0));
        assert_eq!(check_credit(&inv, "Returned", &plan), Ok(()));
    }

    #[test]
    fn full_credit_after_a_part_credit_is_one_balance_line() {
        let items = [Line::item("A", 1.0, 1000.0)];
        let inv = invoice(&items, 150.0, 115.0); // total 1150, 115 already credited
        let plan = full_credit(&inv);
        assert_eq!(plan.lines.len(), 1);
        assert_eq!(plan.lines[0].description, "Balance of invoice INV-0001");
        assert_eq!(plan.tax, 135.0); // 1035 * 150 / 1150
        assert_eq!(plan.subtotal, 900.0);
        assert_eq!(plan.total, 1035.0);
    }

    #[test]
    fn never_more_than_is_left() {
        let items = [Line::item("A", 1.0, 100.0)];
        let inv = invoice(&items, 0.0, 60.0);
        assert_eq!(creditable_amount(inv.total, inv.already_credited), 40.0);
        let plan = part_credit(&[Line::item("A", 1.0, 40.01)], 0.0);
        assert_eq!(
            check_credit(&inv, "x", &plan),
            Err("That's more than can be credited on invoice INV-0001 (40.00 left after earlier credit notes)".into())
        );
        assert!(check_credit(&inv, "x", &part_credit(&[Line::item("A", 1.0, 40.0)], 0.0)).is_ok());
        assert!(check_credit(&inv, " ", &part_credit(&[Line::item("A", 1.0, 1.0)], 0.0)).is_err());
        assert!(check_credit(&inv, "x", &part_credit(&[Line::item("A", 0.0, 1.0)], 0.0)).is_err());
        let draft = CreditedInvoice { status: InvoiceStatus::Draft, ..inv };
        assert!(check_credit(&draft, "x", &part_credit(&[Line::item("A", 1.0, 1.0)], 0.0)).is_err());
    }

    #[test]
    fn part_credit_tax() {
        let items = [Line::item("A", 3.0, 33.33)];
        let inv = invoice(&items, 15.0, 0.0); // subtotal 99.99, total 114.99
        let part = [Line::item("A", 1.0, 33.33)];
        // Tax switched on: 15% of the taxed lines
        assert_eq!(part_credit_auto_tax(&part, true, 15.0, &inv), 5.0);
        // Tax off: in proportion to the invoice's tax, 15 * 33.33 / 99.99 = 5.0
        assert_eq!(part_credit_auto_tax(&part, false, 0.0, &inv), 5.0);
        // No tax on the invoice and tax off: none
        let no_tax = invoice(&items, 0.0, 0.0);
        assert_eq!(part_credit_auto_tax(&part, false, 0.0, &no_tax), 0.0);
    }

    #[test]
    fn rounding_excess_comes_off_the_tax() {
        // 3 x 33.33 with 15% tax = 114.99 total. Crediting all three lines at 15% gives
        // 99.99 + 15.00 = 114.99: fits. Make what's left a cent short to force the trim.
        let items = [Line::item("A", 3.0, 33.33)];
        let inv = invoice(&items, 15.0, 0.01);
        let tax = part_credit_auto_tax(&items, true, 15.0, &inv);
        assert_eq!(tax, 14.99);
    }
}
