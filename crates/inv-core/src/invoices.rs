//! Invoice status, balances, payments and the rules for editing and deleting.
//! Reference: `src/server.js` (`withBalance`, `paymentStatusFor`, `settleInvoice`, the
//! invoice and payment routes, `statementFor`) and `src/overdue.js`.

use crate::money::{format_currency, round_cents};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvoiceStatus {
    Draft,
    Sent,
    Paid,
    Overdue,
}

impl InvoiceStatus {
    pub const ALL: [InvoiceStatus; 4] = [Self::Draft, Self::Sent, Self::Paid, Self::Overdue];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Sent => "sent",
            Self::Paid => "paid",
            Self::Overdue => "overdue",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_str() == s)
    }
}

/// What's still owed: total - payments - credit notes, never below zero. Paid invoices owe
/// nothing, even when marked paid without a payment recorded.
pub fn balance_due(total: f64, status: InvoiceStatus, paid: f64, credited: f64) -> f64 {
    if status == InvoiceStatus::Paid {
        return 0.0;
    }
    (round_cents(total - round_cents(paid) - round_cents(credited))).max(0.0)
}

/// Whether payments and credit notes cover the invoice (`paymentStatusFor`). `paid` is the
/// plain sum of the payments; `credited` is rounded to cents, as in the reference.
pub fn is_covered(total: f64, paid: f64, credited: f64) -> bool {
    paid + round_cents(credited) >= total - 0.004
}

/// `settleInvoice`: the new status, if it changes. Paid once covered; after a payment or
/// credit note is deleted (`reopen`), a Paid invoice no longer covered goes back to Sent
/// (and the overdue check then makes it Overdue if it's past due).
pub fn settle(status: InvoiceStatus, covered: bool, reopen: bool) -> Option<InvoiceStatus> {
    if covered && status != InvoiceStatus::Paid {
        Some(InvoiceStatus::Paid)
    } else if reopen && !covered && status == InvoiceStatus::Paid {
        Some(InvoiceStatus::Sent)
    } else {
        None
    }
}

/// Sent invoices past their due date become Overdue. Drafts are left alone (never sent) and
/// paid invoices are done. Dates compare as `YYYY-MM-DD` text, like the reference's SQL.
pub fn becomes_overdue(status: InvoiceStatus, due_date: &str, today: &str) -> bool {
    status == InvoiceStatus::Sent && due_date.get(..10).unwrap_or(due_date) < today
}

/// After an edit: moving an Overdue invoice's due date to today or later makes it Sent again.
pub fn status_after_edit(status: InvoiceStatus, new_due_date: &str, today: &str) -> InvoiceStatus {
    if status == InvoiceStatus::Overdue && new_due_date.get(..10).unwrap_or(new_due_date) >= today {
        InvoiceStatus::Sent
    } else {
        status
    }
}

/// Emailing a draft invoice marks it Sent.
pub fn status_after_email(status: InvoiceStatus) -> InvoiceStatus {
    if status == InvoiceStatus::Draft { InvoiceStatus::Sent } else { status }
}

/// Whether an invoice can be edited (`PUT /api/invoices/:id`).
pub fn check_can_edit(status: InvoiceStatus, credit_notes: usize) -> Result<(), &'static str> {
    if status == InvoiceStatus::Paid {
        return Err("Paid invoices cannot be edited");
    }
    if credit_notes > 0 {
        return Err("This invoice has credit notes, so it can no longer be edited. Delete its credit notes first.");
    }
    Ok(())
}

/// The fields an invoice must have to be saved.
pub fn check_required(client_id: &str, due_date: &str, line_count: usize) -> Result<(), &'static str> {
    if client_id.is_empty() || due_date.is_empty() || line_count == 0 {
        return Err("Client, due date and at least one item are required");
    }
    Ok(())
}

/// Whether an invoice can be deleted. Credit notes must be deleted first; payments block it,
/// because deleting the invoice would lose the record of money received.
pub fn check_can_delete(
    invoice_number: &str,
    currency: &str,
    credit_note_numbers: &[String],
    payment_amounts: &[f64],
) -> Result<(), String> {
    let n = credit_note_numbers.len();
    if n > 0 {
        return Err(format!(
            "This invoice has credit note{} {}. Delete {} first.",
            if n == 1 { "" } else { "s" },
            credit_note_numbers.join(", "),
            if n == 1 { "it" } else { "them" }
        ));
    }
    let p = payment_amounts.len();
    if p > 0 {
        let paid = round_cents(payment_amounts.iter().fold(0.0, |s, a| s + a));
        return Err(format!(
            "Invoice {invoice_number} has {} recorded ({}). To delete it, first delete {} on the Payments tab. To cancel an invoice that was paid, issue a credit note instead.",
            if p == 1 { "a payment".to_string() } else { format!("{p} payments") },
            format_currency(paid, currency),
            if p == 1 { "the payment" } else { "its payments" }
        ));
    }
    Ok(())
}

/// A client statement's closing balance: sent invoices (drafts aren't owed yet) less the
/// payments and credit notes on them.
pub fn statement_balance(invoice_totals: &[f64], payments: &[f64], credit_notes: &[f64]) -> f64 {
    let sum = |v: &[f64]| v.iter().fold(0.0, |s, a| s + a);
    round_cents(sum(invoice_totals) - sum(payments) - sum(credit_notes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use InvoiceStatus::*;

    #[test]
    fn statuses_round_trip() {
        for s in InvoiceStatus::ALL {
            assert_eq!(InvoiceStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(InvoiceStatus::parse("void"), None);
    }

    #[test]
    fn balances() {
        assert_eq!(balance_due(100.0, Sent, 30.0, 20.0), 50.0);
        assert_eq!(balance_due(100.0, Sent, 80.0, 30.0), 0.0);
        assert_eq!(balance_due(100.0, Paid, 0.0, 0.0), 0.0);
        assert_eq!(balance_due(0.1 + 0.2, Overdue, 0.1, 0.0), 0.2);
    }

    #[test]
    fn paid_once_covered_and_reopened_on_delete() {
        assert!(is_covered(100.0, 99.996, 0.0));
        assert!(!is_covered(100.0, 99.99, 0.0));
        assert!(is_covered(100.0, 60.0, 40.0));
        assert_eq!(settle(Sent, true, false), Some(Paid));
        assert_eq!(settle(Overdue, true, false), Some(Paid));
        assert_eq!(settle(Draft, true, false), Some(Paid));
        assert_eq!(settle(Paid, true, true), None);
        assert_eq!(settle(Paid, false, false), None);
        assert_eq!(settle(Paid, false, true), Some(Sent));
        assert_eq!(settle(Sent, false, true), None);
    }

    #[test]
    fn overdue_rules() {
        assert!(becomes_overdue(Sent, "2026-11-29", "2026-11-30"));
        assert!(!becomes_overdue(Sent, "2026-11-30", "2026-11-30"));
        assert!(!becomes_overdue(Draft, "2020-01-01", "2026-11-30"));
        assert!(!becomes_overdue(Paid, "2020-01-01", "2026-11-30"));
        assert!(becomes_overdue(Sent, "2026-11-29T00:00:00.000Z", "2026-11-30"));
        assert_eq!(status_after_edit(Overdue, "2026-11-30", "2026-11-30"), Sent);
        assert_eq!(status_after_edit(Overdue, "2026-11-29", "2026-11-30"), Overdue);
        assert_eq!(status_after_edit(Draft, "2027-01-01", "2026-11-30"), Draft);
        assert_eq!(status_after_email(Draft), Sent);
        assert_eq!(status_after_email(Overdue), Overdue);
    }

    #[test]
    fn edit_and_delete_rules() {
        assert_eq!(check_can_edit(Paid, 0), Err("Paid invoices cannot be edited"));
        assert!(check_can_edit(Sent, 1).is_err());
        assert_eq!(check_can_edit(Overdue, 0), Ok(()));
        assert!(check_required("c1", "", 1).is_err());
        assert_eq!(
            check_can_delete("INV-0001", "USD", &["CN-0001".into(), "CN-0002".into()], &[]),
            Err("This invoice has credit notes CN-0001, CN-0002. Delete them first.".into())
        );
        assert_eq!(
            check_can_delete("INV-0001", "USD", &[], &[50.0, 25.5]),
            Err("Invoice INV-0001 has 2 payments recorded ($75.50). To delete it, first delete its payments on the Payments tab. To cancel an invoice that was paid, issue a credit note instead.".into())
        );
        assert_eq!(check_can_delete("INV-0001", "USD", &[], &[]), Ok(()));
    }

    #[test]
    fn statement() {
        assert_eq!(statement_balance(&[100.0, 250.5], &[100.0], &[50.25]), 200.25);
    }
}
