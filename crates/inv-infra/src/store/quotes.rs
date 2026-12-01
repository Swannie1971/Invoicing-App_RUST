//! Quotes, and turning them into invoices: in full, or a deposit invoice first and later the
//! final invoice (which takes the deposit off). The rules are in `inv_core::quotes`.

use chrono::NaiveDate;
use inv_core::invoices::InvoiceStatus;
use inv_core::lines::{Line, normalise_items, totals};
use inv_core::numbering::DocKind;
use inv_core::quotes::{self as rules, DepositRequest, DepositTaken, QuoteFigures, QuoteStatus};
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::invoices::{self, Invoice, check_client, day};
use super::{Result, StoreError, business, new_id, numbers, or_null, read_items, refused, write_items};

#[derive(Clone, Debug, PartialEq)]
pub struct Quote {
    pub id: String,
    pub client_id: String,
    pub number: String,
    pub date: String,
    pub valid_until: String,
    pub currency: String,
    pub items: Vec<Line>,
    pub subtotal: f64,
    pub tax: f64,
    pub total: f64,
    pub status: QuoteStatus,
    pub notes: String,
    pub site: String,
    /// The invoice it was converted into (in full, or the final invoice).
    pub converted_invoice_id: Option<String>,
    /// Its deposit invoice, if one was made.
    pub deposit_invoice_id: Option<String>,
    pub created_at: String,
}

/// What a quote form saves.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuoteInput {
    pub client_id: String,
    /// The number typed on a new quote (blank = the next number). Ignored when editing.
    pub number: String,
    /// Blank = today (new) or unchanged (editing).
    pub date: String,
    pub valid_until: String,
    pub items: Vec<Line>,
    pub tax: f64,
    pub notes: String,
    pub site: String,
}

/// How to turn a quote into an invoice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Convert {
    /// All the quote's lines; if a deposit was invoiced, this is the final invoice.
    Full,
    Deposit(DepositRequest),
}

/// The invoice a conversion made.
#[derive(Clone, Debug, PartialEq)]
pub struct Converted {
    pub invoice_id: String,
    pub invoice_number: String,
    /// It's a deposit invoice.
    pub deposit: bool,
    /// It's the final invoice after a deposit.
    pub is_final: bool,
}

fn from_row(conn: &Connection, r: &Row) -> rusqlite::Result<Quote> {
    let id: String = r.get("id")?;
    let items = read_items(conn, "quote_items", "quote_id", &id).map_err(|e| rusqlite::Error::InvalidParameterName(e.to_string()))?;
    let opt = |c: &str| -> rusqlite::Result<String> { Ok(r.get::<_, Option<String>>(c)?.unwrap_or_default()) };
    Ok(Quote {
        client_id: r.get("client_id")?,
        number: r.get("quote_number")?,
        date: day(opt("date")?),
        valid_until: day(opt("valid_until")?),
        currency: r.get::<_, Option<String>>("currency")?.filter(|c| !c.is_empty()).unwrap_or_else(|| "ZAR".into()),
        items,
        subtotal: r.get::<_, Option<f64>>("subtotal")?.unwrap_or(0.0),
        tax: r.get::<_, Option<f64>>("tax")?.unwrap_or(0.0),
        total: r.get::<_, Option<f64>>("total")?.unwrap_or(0.0),
        status: QuoteStatus::parse(&opt("status")?).unwrap_or(QuoteStatus::Draft),
        notes: opt("notes")?,
        site: opt("site")?,
        converted_invoice_id: r.get::<_, Option<String>>("converted_invoice_id")?.filter(|s| !s.is_empty()),
        deposit_invoice_id: r.get::<_, Option<String>>("deposit_invoice_id")?.filter(|s| !s.is_empty()),
        created_at: opt("created_at")?,
        id,
    })
}

/// All quotes, newest first.
pub fn all(conn: &Connection) -> Result<Vec<Quote>> {
    let mut stmt = conn.prepare("SELECT * FROM quotes ORDER BY date DESC, created_at DESC")?;
    let rows = stmt.query_map([], |r| from_row(conn, r))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<Quote>> {
    Ok(conn.query_row("SELECT * FROM quotes WHERE id = ?1", [id], |r| from_row(conn, r)).optional()?)
}

fn must_get(conn: &Connection, id: &str) -> Result<Quote> {
    get(conn, id)?.ok_or(StoreError::NotFound("Quote"))
}

fn check(conn: &Connection, input: &QuoteInput) -> Result<()> {
    rules::check_required(&input.client_id, &input.valid_until, input.items.len()).map_err(|e| StoreError::Refused(e.into()))?;
    check_client(conn, &input.client_id)
}

/// A new draft quote in the business currency.
pub fn create(conn: &Connection, input: &QuoteInput, today: NaiveDate) -> Result<Quote> {
    check(conn, input)?;
    let number = numbers::resolve(conn, DocKind::Quote, &input.number)?;
    let items = normalise_items(&input.items);
    let t = totals(&items, input.tax);
    let id = new_id(conn, "quotes")?;
    let date = if input.date.is_empty() { inv_core::dates::iso(today) } else { input.date.clone() };
    let site: String = input.site.trim().chars().take(500).collect();
    conn.execute(
        "INSERT INTO quotes (id, client_id, quote_number, date, valid_until, status, subtotal, tax, total, currency, notes, site)
         VALUES (?1, ?2, ?3, ?4, ?5, 'draft', ?6, ?7, ?8, ?9, ?10, ?11)",
        params![id, input.client_id, number, date, input.valid_until, t.subtotal, t.tax, t.total, business::currency(conn)?, or_null(&input.notes), or_null(&site)],
    )?;
    write_items(conn, "quote_items", "quote_id", &id, &id, &items)?;
    must_get(conn, &id)
}

/// The quote's deposit invoice, if it has one that still exists. A deposit invoice that was
/// deleted is forgotten, so a new deposit or a full invoice can be made.
pub fn deposit_invoice(conn: &Connection, quote: &Quote) -> Result<Option<Invoice>> {
    let Some(id) = &quote.deposit_invoice_id else { return Ok(None) };
    let invoice = invoices::get(conn, id)?;
    if invoice.is_none() {
        conn.execute("UPDATE quotes SET deposit_invoice_id = NULL WHERE id = ?1", [&quote.id])?;
    }
    Ok(invoice)
}

/// Edits a quote's contents. The number, status and currency stay. Converted quotes, and
/// quotes with a deposit invoice, can't be edited.
pub fn update(conn: &Connection, id: &str, input: &QuoteInput) -> Result<Quote> {
    let existing = must_get(conn, id)?;
    let has_deposit = match &existing.deposit_invoice_id {
        Some(d) => invoices::get(conn, d)?.is_some(),
        None => false,
    };
    rules::check_can_edit(existing.status, has_deposit).map_err(|e| StoreError::Refused(e.into()))?;
    check(conn, input)?;
    let items = normalise_items(&input.items);
    let t = totals(&items, input.tax);
    let date = if input.date.is_empty() { existing.date.clone() } else { input.date.clone() };
    let site: String = input.site.trim().chars().take(500).collect();
    conn.execute(
        "UPDATE quotes SET client_id = ?1, date = ?2, valid_until = ?3, subtotal = ?4, tax = ?5, total = ?6, notes = ?7, site = ?8 WHERE id = ?9",
        params![input.client_id, date, input.valid_until, t.subtotal, t.tax, t.total, or_null(&input.notes), or_null(&site), id],
    )?;
    conn.execute("DELETE FROM quote_items WHERE quote_id = ?1", [id])?;
    let prefix = format!("{id}_{}", chrono::Utc::now().timestamp_millis());
    write_items(conn, "quote_items", "quote_id", id, &prefix, &items)?;
    must_get(conn, id)
}

/// Sets the status by hand (not "converted", and not on a converted quote).
pub fn set_status(conn: &Connection, id: &str, status: QuoteStatus) -> Result<Quote> {
    let quote = must_get(conn, id)?;
    rules::check_status_change(quote.status, status).map_err(|e| StoreError::Refused(e.into()))?;
    conn.execute("UPDATE quotes SET status = ?1 WHERE id = ?2", params![status.as_str(), id])?;
    must_get(conn, id)
}

/// After emailing a quote: a draft becomes Sent.
pub fn mark_emailed(conn: &Connection, id: &str) -> Result<()> {
    conn.execute("UPDATE quotes SET status = 'sent' WHERE id = ?1 AND status = 'draft'", [id])?;
    Ok(())
}

pub fn delete(conn: &Connection, id: &str) -> Result<()> {
    must_get(conn, id)?;
    conn.execute("DELETE FROM quote_items WHERE quote_id = ?1", [id])?;
    conn.execute("DELETE FROM quotes WHERE id = ?1", [id])?;
    Ok(())
}

/// Turns a quote into a draft invoice, dated today and due after the payment terms.
pub fn convert(conn: &Connection, id: &str, how: Convert, today: NaiveDate) -> Result<Converted> {
    let quote = must_get(conn, id)?;
    rules::check_can_convert(quote.status).map_err(|e| StoreError::Refused(e.into()))?;
    let terms = business::get(conn)?.payment_terms_days;
    let date = inv_core::dates::iso(today);
    let due_date = inv_core::dates::iso(inv_core::dates::due_date(today, terms));
    let deposit = deposit_invoice(conn, &quote)?;
    let figures = QuoteFigures {
        number: &quote.number,
        items: &quote.items,
        subtotal: quote.subtotal,
        tax: quote.tax,
        total: quote.total,
        notes: &quote.notes,
    };

    let (draft, is_deposit) = match how {
        Convert::Deposit(request) => (rules::deposit_invoice(&figures, request, deposit.as_ref().map(|d| d.number.as_str())).map_err(StoreError::Refused)?, true),
        Convert::Full => {
            let taken = deposit.as_ref().map(|d| DepositTaken { number: &d.number, subtotal: d.subtotal, tax: d.tax });
            (rules::full_invoice(&figures, taken), false)
        }
    };
    let invoice = Invoice {
        id: new_id(conn, "invoices")?,
        client_id: quote.client_id.clone(),
        number: numbers::allocate(conn, DocKind::Invoice)?,
        date,
        due_date,
        currency: quote.currency.clone(),
        items: draft.items,
        subtotal: draft.subtotal,
        tax: draft.tax,
        total: draft.total,
        status: InvoiceStatus::Draft,
        notes: draft.notes,
        site: quote.site.clone(),
        created_at: String::new(),
        last_reminder_at: None,
        reminder_count: 0,
        emailed_at: None,
        recurring_invoice_id: None,
    };

    if is_deposit {
        // Taking a deposit means the quote was accepted
        let linked = conn.execute(
            "UPDATE quotes SET deposit_invoice_id = ?1, status = 'accepted' WHERE id = ?2 AND status != 'converted' AND deposit_invoice_id IS NULL",
            params![invoice.id, quote.id],
        )?;
        if linked == 0 {
            return refused("This quote already has a deposit invoice");
        }
    } else {
        let marked = conn.execute(
            "UPDATE quotes SET status = 'converted', converted_invoice_id = ?1 WHERE id = ?2 AND status != 'converted'",
            params![invoice.id, quote.id],
        )?;
        if marked == 0 {
            return refused("Quote has already been converted");
        }
    }
    invoices::insert(conn, &invoice)?;
    Ok(Converted { invoice_id: invoice.id, invoice_number: invoice.number, deposit: is_deposit, is_final: !is_deposit && deposit.is_some() })
}
