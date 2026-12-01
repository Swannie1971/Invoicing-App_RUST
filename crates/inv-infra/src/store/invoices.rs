//! Invoices and their lines, balances and status. The rules are in `inv_core::invoices`;
//! this is where they meet the database (`SQLiteInvoiceStore` and the invoice routes).

use chrono::NaiveDate;
use inv_core::invoices::{self as rules, InvoiceStatus};
use inv_core::lines::{Line, normalise_items, totals};
use inv_core::money::round_cents;
use inv_core::numbering::DocKind;
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{Result, StoreError, business, new_id, numbers, or_null, read_items, refused, write_items};

#[derive(Clone, Debug, PartialEq)]
pub struct Invoice {
    pub id: String,
    pub client_id: String,
    pub number: String,
    /// `YYYY-MM-DD`
    pub date: String,
    pub due_date: String,
    pub currency: String,
    pub items: Vec<Line>,
    pub subtotal: f64,
    pub tax: f64,
    pub total: f64,
    pub status: InvoiceStatus,
    pub notes: String,
    pub site: String,
    pub created_at: String,
    pub last_reminder_at: Option<String>,
    pub reminder_count: i64,
    pub emailed_at: Option<String>,
    /// The recurring schedule that made it, if any.
    pub recurring_invoice_id: Option<String>,
}

/// What an invoice form saves. The number, status and currency are set by the app.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InvoiceInput {
    pub client_id: String,
    /// The number typed on a new invoice (blank = the next number). Ignored when editing.
    pub number: String,
    /// Blank = today (new) or unchanged (editing).
    pub date: String,
    pub due_date: String,
    pub items: Vec<Line>,
    /// The tax as the form worked it out (see `inv_core::lines::auto_tax`).
    pub tax: f64,
    pub notes: String,
    pub site: String,
}

/// An invoice with what's been paid and credited on it, and what's still owed.
#[derive(Clone, Debug, PartialEq)]
pub struct InvoiceBalance {
    pub invoice: Invoice,
    pub amount_paid: f64,
    pub amount_credited: f64,
    pub balance_due: f64,
}

/// `YYYY-MM-DD` from a stored date that may be an ISO timestamp.
pub(crate) fn day(value: String) -> String {
    match value.split_once('T') {
        Some((d, _)) if !d.is_empty() => d.to_string(),
        _ => value,
    }
}

fn from_row(conn: &Connection, r: &Row) -> rusqlite::Result<Invoice> {
    let id: String = r.get("id")?;
    let items = read_items(conn, "invoice_items", "invoice_id", &id).map_err(|e| match e {
        StoreError::Db(crate::db::DbError::Sql(e)) => e,
        other => rusqlite::Error::InvalidParameterName(other.to_string()),
    })?;
    let opt = |c: &str| -> rusqlite::Result<String> { Ok(r.get::<_, Option<String>>(c)?.unwrap_or_default()) };
    Ok(Invoice {
        client_id: r.get("client_id")?,
        number: r.get("invoice_number")?,
        date: day(opt("date")?),
        due_date: day(opt("due_date")?),
        currency: r.get::<_, Option<String>>("currency")?.filter(|c| !c.is_empty()).unwrap_or_else(|| "ZAR".into()),
        items,
        subtotal: r.get::<_, Option<f64>>("subtotal")?.unwrap_or(0.0),
        tax: r.get::<_, Option<f64>>("tax")?.unwrap_or(0.0),
        total: r.get::<_, Option<f64>>("total")?.unwrap_or(0.0),
        status: InvoiceStatus::parse(&opt("status")?).unwrap_or(InvoiceStatus::Draft),
        notes: opt("notes")?,
        site: opt("site")?,
        created_at: opt("created_at")?,
        last_reminder_at: r.get("last_reminder_at")?,
        reminder_count: r.get::<_, Option<i64>>("reminder_count")?.unwrap_or(0),
        emailed_at: r.get("emailed_at")?,
        recurring_invoice_id: r.get("recurring_invoice_id")?,
        id,
    })
}

/// All invoices, newest first.
pub fn all(conn: &Connection) -> Result<Vec<Invoice>> {
    let mut stmt = conn.prepare("SELECT * FROM invoices ORDER BY date DESC")?;
    let rows = stmt.query_map([], |r| from_row(conn, r))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<Invoice>> {
    Ok(conn.query_row("SELECT * FROM invoices WHERE id = ?1", [id], |r| from_row(conn, r)).optional()?)
}

pub(crate) fn must_get(conn: &Connection, id: &str) -> Result<Invoice> {
    get(conn, id)?.ok_or(StoreError::NotFound("Invoice"))
}

/// Sum of the payments on an invoice (not rounded).
pub fn total_paid(conn: &Connection, id: &str) -> Result<f64> {
    Ok(conn.query_row("SELECT COALESCE(SUM(amount), 0) FROM payments WHERE invoice_id = ?1", [id], |r| r.get(0))?)
}

/// Sum of the credit notes on an invoice (not rounded).
pub fn total_credited(conn: &Connection, id: &str) -> Result<f64> {
    Ok(conn.query_row("SELECT COALESCE(SUM(total), 0) FROM credit_notes WHERE invoice_id = ?1", [id], |r| r.get(0))?)
}

/// An invoice with its balance (`withBalance`).
pub fn with_balance(conn: &Connection, invoice: Invoice) -> Result<InvoiceBalance> {
    let amount_paid = round_cents(total_paid(conn, &invoice.id)?);
    let amount_credited = round_cents(total_credited(conn, &invoice.id)?);
    let balance_due = rules::balance_due(invoice.total, invoice.status, amount_paid, amount_credited);
    Ok(InvoiceBalance { invoice, amount_paid, amount_credited, balance_due })
}

/// All invoices with their balances, newest first.
pub fn all_with_balances(conn: &Connection) -> Result<Vec<InvoiceBalance>> {
    all(conn)?.into_iter().map(|i| with_balance(conn, i)).collect()
}

/// Inserts an invoice and its lines (also used for invoices made from quotes and schedules).
pub(crate) fn insert(conn: &Connection, invoice: &Invoice) -> Result<()> {
    conn.execute(
        "INSERT INTO invoices (id, client_id, invoice_number, date, due_date, status, subtotal, tax, total, currency, notes, site, recurring_invoice_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            invoice.id,
            invoice.client_id,
            invoice.number,
            invoice.date,
            invoice.due_date,
            invoice.status.as_str(),
            invoice.subtotal,
            invoice.tax,
            invoice.total,
            invoice.currency,
            or_null(&invoice.notes),
            or_null(&invoice.site),
            invoice.recurring_invoice_id,
        ],
    )?;
    write_items(conn, "invoice_items", "invoice_id", &invoice.id, &invoice.id, &invoice.items)
}

/// A new draft invoice in the business currency. `today` fills in a blank date.
pub fn create(conn: &Connection, input: &InvoiceInput, today: NaiveDate) -> Result<Invoice> {
    rules::check_required(&input.client_id, &input.due_date, input.items.len()).map_err(|e| StoreError::Refused(e.into()))?;
    check_client(conn, &input.client_id)?;
    let number = numbers::resolve(conn, DocKind::Invoice, &input.number)?;
    let items = normalise_items(&input.items);
    let t = totals(&items, input.tax);
    let invoice = Invoice {
        id: new_id(conn, "invoices")?,
        client_id: input.client_id.clone(),
        number,
        date: if input.date.is_empty() { inv_core::dates::iso(today) } else { input.date.clone() },
        due_date: input.due_date.clone(),
        currency: business::currency(conn)?,
        items,
        subtotal: t.subtotal,
        tax: t.tax,
        total: t.total,
        status: InvoiceStatus::Draft,
        notes: input.notes.clone(),
        site: input.site.trim().chars().take(500).collect(),
        created_at: String::new(),
        last_reminder_at: None,
        reminder_count: 0,
        emailed_at: None,
        recurring_invoice_id: None,
    };
    insert(conn, &invoice)?;
    must_get(conn, &invoice.id)
}

/// Edits an invoice's client, dates, lines, tax, notes and site. The number, status and
/// currency stay. Paid invoices and invoices with credit notes can't be edited. Moving an
/// overdue invoice's due date to today or later makes it Sent again.
pub fn update(conn: &Connection, id: &str, input: &InvoiceInput, today: NaiveDate) -> Result<Invoice> {
    let existing = must_get(conn, id)?;
    let credit_notes: i64 = conn.query_row("SELECT COUNT(*) FROM credit_notes WHERE invoice_id = ?1", [id], |r| r.get(0))?;
    rules::check_can_edit(existing.status, credit_notes as usize).map_err(|e| StoreError::Refused(e.into()))?;
    rules::check_required(&input.client_id, &input.due_date, input.items.len()).map_err(|e| StoreError::Refused(e.into()))?;
    check_client(conn, &input.client_id)?;

    let items = normalise_items(&input.items);
    let t = totals(&items, input.tax);
    let date = if input.date.is_empty() { existing.date.clone() } else { input.date.clone() };
    let site: String = input.site.trim().chars().take(500).collect();
    conn.execute(
        "UPDATE invoices SET client_id = ?1, date = ?2, due_date = ?3, subtotal = ?4, tax = ?5, total = ?6, notes = ?7, site = ?8 WHERE id = ?9",
        params![input.client_id, date, input.due_date, t.subtotal, t.tax, t.total, or_null(&input.notes), or_null(&site), id],
    )?;
    conn.execute("DELETE FROM invoice_items WHERE invoice_id = ?1", [id])?;
    // Timestamped line ids, so re-saving never collides with the ids being replaced
    let prefix = format!("{id}_{}", chrono::Utc::now().timestamp_millis());
    write_items(conn, "invoice_items", "invoice_id", id, &prefix, &items)?;

    let status = rules::status_after_edit(existing.status, &input.due_date, &inv_core::dates::iso(today));
    if status != existing.status {
        set_status_raw(conn, id, status)?;
    }
    must_get(conn, id)
}

/// Deletes an invoice. Refused while it has credit notes or payments (delete those first; to
/// cancel a paid invoice, issue a credit note).
pub fn delete(conn: &Connection, id: &str) -> Result<()> {
    let invoice = must_get(conn, id)?;
    let mut stmt = conn.prepare("SELECT credit_number FROM credit_notes WHERE invoice_id = ?1 ORDER BY date")?;
    let credit_numbers: Vec<String> = stmt.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    let mut stmt = conn.prepare("SELECT amount FROM payments WHERE invoice_id = ?1")?;
    let payments: Vec<f64> = stmt.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    rules::check_can_delete(&invoice.number, &invoice.currency, &credit_numbers, &payments).map_err(StoreError::Refused)?;
    conn.execute("DELETE FROM invoice_items WHERE invoice_id = ?1", [id])?;
    conn.execute("DELETE FROM invoices WHERE id = ?1", [id])?;
    Ok(())
}

fn set_status_raw(conn: &Connection, id: &str, status: InvoiceStatus) -> Result<()> {
    conn.execute("UPDATE invoices SET status = ?1 WHERE id = ?2", params![status.as_str(), id])?;
    Ok(())
}

/// Sets the status by hand (any of Draft, Sent, Paid, Overdue).
pub fn set_status(conn: &Connection, id: &str, status: InvoiceStatus) -> Result<Invoice> {
    must_get(conn, id)?;
    set_status_raw(conn, id, status)?;
    must_get(conn, id)
}

/// After emailing: remember when, and a draft becomes Sent.
pub fn mark_emailed(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "UPDATE invoices SET emailed_at = ?1, status = CASE WHEN status = 'draft' THEN 'sent' ELSE status END WHERE id = ?2",
        params![now_iso(), id],
    )?;
    Ok(())
}

/// After an overdue reminder was sent.
pub fn record_reminder(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "UPDATE invoices SET reminder_count = COALESCE(reminder_count, 0) + 1, last_reminder_at = ?1 WHERE id = ?2",
        params![now_iso(), id],
    )?;
    Ok(())
}

/// The time now as JavaScript's `toISOString()` writes it (UTC, milliseconds).
pub(crate) fn now_iso() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// Paid once payments and credit notes cover the total; after a payment or credit note is
/// deleted (`reopen`), a Paid invoice no longer covered goes back to Sent (`settleInvoice`).
pub fn settle(conn: &Connection, id: &str, reopen: bool) -> Result<()> {
    let Some(invoice) = get(conn, id)? else { return Ok(()) };
    let covered = rules::is_covered(invoice.total, total_paid(conn, id)?, total_credited(conn, id)?);
    if let Some(status) = rules::settle(invoice.status, covered, reopen) {
        set_status_raw(conn, id, status)?;
    }
    Ok(())
}

/// Sent invoices past their due date become Overdue. Returns (id, number) of each one changed.
pub fn mark_overdue(conn: &Connection, today: NaiveDate) -> Result<Vec<(String, String)>> {
    let today = inv_core::dates::iso(today);
    let mut stmt = conn.prepare("SELECT id, invoice_number FROM invoices WHERE status = 'sent' AND substr(due_date, 1, 10) < ?1")?;
    let due: Vec<(String, String)> = stmt.query_map([&today], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    for (id, _) in &due {
        set_status_raw(conn, id, InvoiceStatus::Overdue)?;
    }
    Ok(due)
}

/// What the PDF needs to know about payments and credits (`paymentStatusFor`).
pub fn payment_status(conn: &Connection, invoice: &Invoice) -> Result<crate::pdf::invoice::PaymentStatus> {
    Ok(crate::pdf::invoice::PaymentStatus {
        total_paid: total_paid(conn, &invoice.id)?,
        total_credited: round_cents(total_credited(conn, &invoice.id)?),
    })
}

/// Refuses with the message shown when there's no such client.
pub(crate) fn check_client(conn: &Connection, client_id: &str) -> Result<()> {
    let exists = conn.query_row("SELECT 1 FROM clients WHERE id = ?1", [client_id], |_| Ok(())).optional()?.is_some();
    if exists { Ok(()) } else { refused("Choose a client") }
}
