//! Quotes, deposit invoices and the final invoice.
//!
//! A quote can be turned into one invoice for everything, or first a deposit invoice (a % or
//! a fixed amount, with tax in the same proportion as the quote) and later the final
//! invoice, which repeats the quote's lines and takes the deposit off with a "Less deposit"
//! line, so deposit + final equal the quote to the cent.
//! Reference: `src/server.js` (`PUT /api/quotes/:id`, `PATCH .../status`, `POST .../convert`).

use crate::lines::{Line, normalise_items};
use crate::money::{fixed_2, round_cents};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuoteStatus {
    Draft,
    Sent,
    Accepted,
    Declined,
    Expired,
    /// Turned into an invoice (set by converting, never chosen by hand).
    Converted,
}

impl QuoteStatus {
    pub const ALL: [QuoteStatus; 6] =
        [Self::Draft, Self::Sent, Self::Accepted, Self::Declined, Self::Expired, Self::Converted];
    /// The statuses that can be chosen by hand.
    pub const CHOOSABLE: [QuoteStatus; 5] = [Self::Draft, Self::Sent, Self::Accepted, Self::Declined, Self::Expired];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Sent => "sent",
            Self::Accepted => "accepted",
            Self::Declined => "declined",
            Self::Expired => "expired",
            Self::Converted => "converted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_str() == s)
    }
}

/// Whether a quote can be edited. `has_deposit`: a deposit invoice exists for it.
pub fn check_can_edit(status: QuoteStatus, has_deposit: bool) -> Result<(), &'static str> {
    if status == QuoteStatus::Converted {
        return Err("Converted quotes cannot be edited");
    }
    if has_deposit {
        return Err("A deposit has been invoiced for this quote, so it can no longer be edited");
    }
    Ok(())
}

/// The fields a quote must have to be saved.
pub fn check_required(client_id: &str, valid_until: &str, line_count: usize) -> Result<(), &'static str> {
    if client_id.is_empty() || valid_until.is_empty() || line_count == 0 {
        return Err("Client, valid-until date and at least one item are required");
    }
    Ok(())
}

/// Whether the status can be changed by hand.
pub fn check_status_change(current: QuoteStatus, new: QuoteStatus) -> Result<(), &'static str> {
    if !QuoteStatus::CHOOSABLE.contains(&new) {
        return Err("Invalid status");
    }
    if current == QuoteStatus::Converted {
        return Err("Quote has already been converted to an invoice");
    }
    Ok(())
}

/// Whether a quote can be turned into an invoice.
pub fn check_can_convert(status: QuoteStatus) -> Result<(), &'static str> {
    match status {
        QuoteStatus::Converted => Err("Quote has already been converted to an invoice"),
        QuoteStatus::Declined => Err("Declined quotes cannot be converted"),
        _ => Ok(()),
    }
}

/// The quote figures a conversion works from.
#[derive(Clone, Debug)]
pub struct QuoteFigures<'a> {
    pub number: &'a str,
    pub items: &'a [Line],
    pub subtotal: f64,
    pub tax: f64,
    pub total: f64,
    pub notes: &'a str,
}

/// How big the deposit is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DepositRequest {
    /// A fixed amount, tax included.
    Amount(f64),
    /// A percentage of the quote total (must be between 0 and 100, exclusive).
    Percent(f64),
}

/// The contents of a new invoice made from a quote.
#[derive(Clone, Debug, PartialEq)]
pub struct InvoiceDraft {
    pub items: Vec<Line>,
    pub subtotal: f64,
    pub tax: f64,
    pub total: f64,
    pub notes: String,
}

/// The deposit invoice for a quote. `existing_deposit`: the number of a deposit invoice the
/// quote already has, if any.
pub fn deposit_invoice(q: &QuoteFigures, request: DepositRequest, existing_deposit: Option<&str>) -> Result<InvoiceDraft, String> {
    if let Some(number) = existing_deposit {
        return Err(format!("This quote already has deposit invoice {number}"));
    }
    let (deposit_total, label) = match request {
        DepositRequest::Amount(a) => (round_cents(a), "Deposit".to_string()),
        DepositRequest::Percent(p) => {
            if !(p > 0.0 && p < 100.0) {
                return Err("The deposit percentage must be between 1 and 99".into());
            }
            // `Number(percent.toFixed(2))` prints 50 as "50" and 12.5 as "12.5", as Rust does.
            (round_cents(q.total * p / 100.0), format!("Deposit ({}%)", fixed_2(p)))
        }
    };
    if !(deposit_total > 0.0) || deposit_total >= q.total {
        return Err("The deposit must be more than zero and less than the quote total".into());
    }
    // Tax in the same proportion as the quote, so deposit + final add up exactly
    let tax = if q.total > 0.0 { round_cents(q.tax * deposit_total / q.total) } else { 0.0 };
    let subtotal = round_cents(deposit_total - tax);
    let line = Line {
        description: format!("{label} for quotation {}", q.number),
        quantity: 1.0,
        rate: subtotal,
        amount: subtotal,
        ..Default::default()
    };
    Ok(InvoiceDraft {
        items: vec![line],
        subtotal,
        tax,
        total: deposit_total,
        notes: format!("Deposit for quotation {}. The balance will be invoiced when the work is completed.", q.number),
    })
}

/// The deposit invoice a final invoice takes off.
#[derive(Clone, Copy, Debug)]
pub struct DepositTaken<'a> {
    pub number: &'a str,
    pub subtotal: f64,
    pub tax: f64,
}

/// The invoice for the whole quote. With a deposit, this is the final invoice: the quote's
/// lines plus a "Less deposit" line, and the deposit's subtotal and tax taken off.
pub fn full_invoice(q: &QuoteFigures, deposit: Option<DepositTaken>) -> InvoiceDraft {
    let based_on = if q.notes.is_empty() {
        format!("Based on quotation {}", q.number)
    } else {
        format!("{}\n\nBased on quotation {}", q.notes, q.number)
    };
    match deposit {
        None => InvoiceDraft {
            items: q.items.to_vec(),
            subtotal: q.subtotal,
            tax: q.tax,
            total: round_cents(q.subtotal + q.tax),
            notes: based_on,
        },
        Some(d) => {
            let mut items = q.items.to_vec();
            items.push(Line {
                description: format!("Less deposit (invoice {})", d.number),
                quantity: 1.0,
                rate: d.subtotal,
                is_discount: true,
                ..Default::default()
            });
            let subtotal = round_cents(q.subtotal - d.subtotal);
            let tax = round_cents(q.tax - d.tax);
            InvoiceDraft {
                items: normalise_items(&items),
                subtotal,
                tax,
                total: round_cents(subtotal + tax),
                notes: format!("{based_on}. Deposit invoiced on {}.", d.number),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lines::subtotal;

    fn quote<'a>(items: &'a [Line], tax: f64, notes: &'a str) -> QuoteFigures<'a> {
        let sub = subtotal(items);
        QuoteFigures { number: "QUO-0004", items, subtotal: sub, tax, total: sub + tax, notes }
    }

    #[test]
    fn statuses_and_rules() {
        for s in QuoteStatus::ALL {
            assert_eq!(QuoteStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(check_can_edit(QuoteStatus::Sent, true), Err("A deposit has been invoiced for this quote, so it can no longer be edited"));
        assert_eq!(check_can_edit(QuoteStatus::Converted, false), Err("Converted quotes cannot be edited"));
        assert_eq!(check_can_edit(QuoteStatus::Accepted, false), Ok(()));
        assert_eq!(check_status_change(QuoteStatus::Sent, QuoteStatus::Converted), Err("Invalid status"));
        assert!(check_status_change(QuoteStatus::Converted, QuoteStatus::Sent).is_err());
        assert_eq!(check_can_convert(QuoteStatus::Declined), Err("Declined quotes cannot be converted"));
        assert_eq!(check_can_convert(QuoteStatus::Expired), Ok(()));
    }

    #[test]
    fn deposit_by_percent() {
        let items = [Line::item("Install", 1.0, 1000.0)];
        let q = quote(&items, 150.0, "");
        let d = deposit_invoice(&q, DepositRequest::Percent(50.0), None).unwrap();
        assert_eq!(d.total, 575.0);
        assert_eq!(d.tax, 75.0);
        assert_eq!(d.subtotal, 500.0);
        assert_eq!(d.items[0].description, "Deposit (50%) for quotation QUO-0004");
        let d = deposit_invoice(&q, DepositRequest::Percent(12.345), None).unwrap();
        assert_eq!(d.items[0].description, "Deposit (12.35%) for quotation QUO-0004");
        assert!(deposit_invoice(&q, DepositRequest::Percent(100.0), None).is_err());
        assert!(deposit_invoice(&q, DepositRequest::Percent(0.0), None).is_err());
        assert_eq!(
            deposit_invoice(&q, DepositRequest::Percent(10.0), Some("INV-0009")),
            Err("This quote already has deposit invoice INV-0009".into())
        );
    }

    #[test]
    fn deposit_by_amount() {
        let items = [Line::item("Install", 1.0, 1000.0)];
        let q = quote(&items, 150.0, "");
        let d = deposit_invoice(&q, DepositRequest::Amount(300.0), None).unwrap();
        assert_eq!(d.items[0].description, "Deposit for quotation QUO-0004");
        assert_eq!(d.total, 300.0);
        assert_eq!(d.tax, 39.13); // 150 * 300 / 1150 = 39.1304
        assert_eq!(d.subtotal, 260.87);
        assert!(deposit_invoice(&q, DepositRequest::Amount(1150.0), None).is_err());
        assert!(deposit_invoice(&q, DepositRequest::Amount(0.0), None).is_err());
    }

    #[test]
    fn deposit_plus_final_equals_the_quote() {
        let mut labour = Line::item("Labour", 7.5, 85.0);
        labour.taxable = false;
        let items = normalise_items(&[Line::item("Camera", 3.0, 149.99), labour, Line::percent_discount("Promo", 5.0)]);
        let q = quote(&items, 67.5, "Thanks");
        for request in [DepositRequest::Percent(33.0), DepositRequest::Amount(400.0), DepositRequest::Percent(1.0)] {
            let dep = deposit_invoice(&q, request, None).unwrap();
            let fin = full_invoice(&q, Some(DepositTaken { number: "INV-0010", subtotal: dep.subtotal, tax: dep.tax }));
            assert_eq!(round_cents(dep.total + fin.total), round_cents(q.total), "{request:?}");
            assert_eq!(round_cents(dep.subtotal + fin.subtotal), round_cents(q.subtotal));
            let last = fin.items.last().unwrap();
            assert_eq!(last.description, "Less deposit (invoice INV-0010)");
            assert_eq!(last.amount, -dep.subtotal);
            assert_eq!(fin.notes, "Thanks\n\nBased on quotation QUO-0004. Deposit invoiced on INV-0010.");
        }
    }

    #[test]
    fn full_invoice_without_deposit() {
        let items = [Line::item("A", 2.0, 10.0)];
        let q = quote(&items, 3.0, "");
        let inv = full_invoice(&q, None);
        assert_eq!(inv.items, items.to_vec());
        assert_eq!((inv.subtotal, inv.tax, inv.total), (20.0, 3.0, 23.0));
        assert_eq!(inv.notes, "Based on quotation QUO-0004");
    }
}
