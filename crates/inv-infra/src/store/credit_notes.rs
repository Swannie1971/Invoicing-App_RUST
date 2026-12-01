//! Credit notes: they reduce what's owed on an invoice (refunds, returns, corrections). They
//! can't be edited once issued; delete and issue a new one instead. The rules are in
//! `inv_core::credit`.

use chrono::NaiveDate;
use inv_core::credit::{self as rules, CreditedInvoice};
use inv_core::lines::Line;
use inv_core::numbering::DocKind;
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::invoices::{self, day, now_iso};
use super::{Result, StoreError, new_id, numbers, or_null, read_items, refused, write_items};

#[derive(Clone, Debug, PartialEq)]
pub struct CreditNote {
    pub id: String,
    pub client_id: String,
    pub invoice_id: String,
    /// The credited invoice's number (None if it's gone).
    pub invoice_number: Option<String>,
    pub number: String,
    pub date: String,
    pub reason: String,
    pub items: Vec<Line>,
    pub subtotal: f64,
    pub tax: f64,
    pub total: f64,
    pub currency: String,
    pub emailed_at: Option<String>,
    pub created_at: String,
}

/// What the credit note form saves.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CreditInput {
    pub invoice_id: String,
    /// Blank = the next number.
    pub number: String,
    /// Blank = today.
    pub date: String,
    pub reason: String,
    /// "Full invoice": everything not yet credited. Otherwise "Part": `items` and `tax`.
    pub full: bool,
    pub items: Vec<Line>,
    /// The tax from the Part form (see `inv_core::credit::part_credit_auto_tax`).
    pub tax: f64,
}

const SELECT: &str = "SELECT credit_notes.*, invoices.invoice_number FROM credit_notes LEFT JOIN invoices ON invoices.id = credit_notes.invoice_id";

fn from_row(conn: &Connection, r: &Row) -> rusqlite::Result<CreditNote> {
    let id: String = r.get("id")?;
    let items = read_items(conn, "credit_note_items", "credit_note_id", &id).map_err(|e| rusqlite::Error::InvalidParameterName(e.to_string()))?;
    let opt = |c: &str| -> rusqlite::Result<String> { Ok(r.get::<_, Option<String>>(c)?.unwrap_or_default()) };
    Ok(CreditNote {
        client_id: r.get("client_id")?,
        invoice_id: r.get("invoice_id")?,
        invoice_number: r.get("invoice_number")?,
        number: r.get("credit_number")?,
        date: day(opt("date")?),
        reason: opt("reason")?,
        items,
        subtotal: r.get::<_, Option<f64>>("subtotal")?.unwrap_or(0.0),
        tax: r.get::<_, Option<f64>>("tax")?.unwrap_or(0.0),
        total: r.get::<_, Option<f64>>("total")?.unwrap_or(0.0),
        currency: r.get::<_, Option<String>>("currency")?.unwrap_or_else(|| "ZAR".into()),
        emailed_at: r.get::<_, Option<String>>("emailed_at")?.filter(|s| !s.is_empty()),
        created_at: opt("created_at")?,
        id,
    })
}

fn list(conn: &Connection, sql: &str, arg: Option<&str>) -> Result<Vec<CreditNote>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = match arg {
        Some(a) => stmt.query_map([a], |r| from_row(conn, r))?.collect::<rusqlite::Result<Vec<_>>>()?,
        None => stmt.query_map([], |r| from_row(conn, r))?.collect::<rusqlite::Result<Vec<_>>>()?,
    };
    Ok(rows)
}

/// All credit notes, newest first.
pub fn all(conn: &Connection) -> Result<Vec<CreditNote>> {
    list(conn, &format!("{SELECT} ORDER BY credit_notes.date DESC, credit_notes.created_at DESC"), None)
}

pub fn for_invoice(conn: &Connection, invoice_id: &str) -> Result<Vec<CreditNote>> {
    list(conn, &format!("{SELECT} WHERE credit_notes.invoice_id = ?1 ORDER BY credit_notes.date"), Some(invoice_id))
}

pub fn for_client(conn: &Connection, client_id: &str) -> Result<Vec<CreditNote>> {
    list(conn, &format!("{SELECT} WHERE credit_notes.client_id = ?1 ORDER BY credit_notes.date"), Some(client_id))
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<CreditNote>> {
    Ok(conn.query_row(&format!("{SELECT} WHERE credit_notes.id = ?1"), [id], |r| from_row(conn, r)).optional()?)
}

/// Issues a credit note against a sent invoice, then settles the invoice.
pub fn create(conn: &Connection, input: &CreditInput, today: NaiveDate) -> Result<CreditNote> {
    let Some(invoice) = invoices::get(conn, &input.invoice_id)? else {
        return refused("Choose the invoice to credit");
    };
    let credited = CreditedInvoice {
        number: &invoice.number,
        status: invoice.status,
        items: &invoice.items,
        subtotal: invoice.subtotal,
        tax: invoice.tax,
        total: invoice.total,
        already_credited: invoices::total_credited(conn, &invoice.id)?,
    };
    // In the original's order: draft and reason first, then the lines, then the amounts
    rules::check_invoice_and_reason(invoice.status, &input.reason).map_err(StoreError::Refused)?;
    if !input.full {
        rules::check_part_lines(&input.items).map_err(|e| StoreError::Refused(e.into()))?;
    }
    let plan = if input.full { rules::full_credit(&credited) } else { rules::part_credit(&input.items, input.tax) };
    rules::check_credit(&credited, &input.reason, &plan).map_err(StoreError::Refused)?;

    let number = numbers::resolve(conn, DocKind::CreditNote, &input.number)?;
    let id = new_id(conn, "credit_notes")?;
    let date = if input.date.is_empty() { inv_core::dates::iso(today) } else { input.date.clone() };
    conn.execute(
        "INSERT INTO credit_notes (id, client_id, invoice_id, credit_number, date, reason, subtotal, tax, total, currency)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![id, invoice.client_id, invoice.id, number, date, or_null(input.reason.trim()), plan.subtotal, plan.tax, plan.total, invoice.currency],
    )?;
    write_items(conn, "credit_note_items", "credit_note_id", &id, &id, &plan.lines)?;
    invoices::settle(conn, &invoice.id, false)?;
    get(conn, &id)?.ok_or(StoreError::NotFound("Credit note"))
}

/// Deletes a credit note; the invoice is owed again (Sent, or Overdue if past due). Returns the
/// deleted note, so the screen can warn if it had already been emailed.
pub fn delete(conn: &Connection, id: &str, today: NaiveDate) -> Result<CreditNote> {
    let note = get(conn, id)?.ok_or(StoreError::NotFound("Credit note"))?;
    conn.execute("DELETE FROM credit_note_items WHERE credit_note_id = ?1", [id])?;
    conn.execute("DELETE FROM credit_notes WHERE id = ?1", [id])?;
    invoices::settle(conn, &note.invoice_id, true)?;
    invoices::mark_overdue(conn, today)?;
    Ok(note)
}

pub fn mark_emailed(conn: &Connection, id: &str) -> Result<()> {
    conn.execute("UPDATE credit_notes SET emailed_at = ?1 WHERE id = ?2", params![now_iso(), id])?;
    Ok(())
}
