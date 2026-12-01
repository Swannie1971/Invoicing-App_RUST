//! Payments against invoices. Recording one marks the invoice Paid once payments and credit
//! notes cover it; deleting one reopens it (Sent, or Overdue if past due).

use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::invoices::{self, day};
use super::{Result, StoreError, new_id, or_null, refused};

pub const METHODS: [&str; 5] = ["bank_transfer", "cash", "check", "credit_card", "other"];

#[derive(Clone, Debug, PartialEq)]
pub struct Payment {
    pub id: String,
    pub invoice_id: String,
    pub client_id: String,
    pub amount: f64,
    pub payment_date: String,
    /// bank_transfer, cash, check, credit_card or other
    pub method: String,
    pub reference: String,
    pub notes: String,
    pub created_at: String,
    /// From the invoice and client (None if they're gone).
    pub invoice_number: Option<String>,
    pub currency: Option<String>,
    pub client_name: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaymentInput {
    pub invoice_id: String,
    pub amount: f64,
    /// Blank = today.
    pub payment_date: String,
    /// Blank = bank_transfer.
    pub method: String,
    pub reference: String,
    pub notes: String,
}

const SELECT: &str = "SELECT p.*, i.invoice_number, i.currency, c.name AS client_name
    FROM payments p LEFT JOIN invoices i ON p.invoice_id = i.id LEFT JOIN clients c ON p.client_id = c.id";

fn from_row(r: &Row) -> rusqlite::Result<Payment> {
    let opt = |c: &str| -> rusqlite::Result<String> { Ok(r.get::<_, Option<String>>(c)?.unwrap_or_default()) };
    Ok(Payment {
        id: r.get("id")?,
        invoice_id: r.get("invoice_id")?,
        client_id: r.get("client_id")?,
        amount: r.get::<_, Option<f64>>("amount")?.unwrap_or(0.0),
        payment_date: day(opt("payment_date")?),
        method: Some(opt("payment_method")?).filter(|m| !m.is_empty()).unwrap_or_else(|| "bank_transfer".into()),
        reference: opt("reference")?,
        notes: opt("notes")?,
        created_at: opt("created_at")?,
        invoice_number: r.get("invoice_number")?,
        currency: r.get("currency")?,
        client_name: r.get("client_name")?,
    })
}

fn list(conn: &Connection, filter: &str, arg: Option<&str>) -> Result<Vec<Payment>> {
    let mut stmt = conn.prepare(&format!("{SELECT} {filter} ORDER BY p.payment_date DESC"))?;
    let rows = match arg {
        Some(a) => stmt.query_map([a], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?,
        None => stmt.query_map([], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?,
    };
    Ok(rows)
}

/// All payments, newest first.
pub fn all(conn: &Connection) -> Result<Vec<Payment>> {
    list(conn, "", None)
}

pub fn for_invoice(conn: &Connection, invoice_id: &str) -> Result<Vec<Payment>> {
    list(conn, "WHERE p.invoice_id = ?1", Some(invoice_id))
}

pub fn for_client(conn: &Connection, client_id: &str) -> Result<Vec<Payment>> {
    list(conn, "WHERE p.client_id = ?1", Some(client_id))
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<Payment>> {
    Ok(conn.query_row(&format!("{SELECT} WHERE p.id = ?1"), [id], from_row).optional()?)
}

/// Records a payment for the invoice's client, then settles the invoice.
pub fn create(conn: &Connection, input: &PaymentInput, today: NaiveDate) -> Result<Payment> {
    let Some(invoice) = invoices::get(conn, &input.invoice_id)? else {
        return refused("Choose the invoice that was paid");
    };
    if !input.amount.is_finite() {
        return refused("Enter the amount paid");
    }
    let method = if input.method.is_empty() { "bank_transfer" } else { input.method.as_str() };
    let date = if input.payment_date.is_empty() { inv_core::dates::iso(today) } else { input.payment_date.clone() };
    let id = new_id(conn, "payments")?;
    conn.execute(
        "INSERT INTO payments (id, invoice_id, client_id, amount, payment_date, payment_method, reference, notes) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![id, invoice.id, invoice.client_id, input.amount, date, method, or_null(&input.reference), or_null(&input.notes)],
    )?;
    invoices::settle(conn, &invoice.id, false)?;
    get(conn, &id)?.ok_or(StoreError::NotFound("Payment"))
}

/// Deletes a payment. The invoice is owed again: back to Sent, or Overdue if it's past due.
pub fn delete(conn: &Connection, id: &str, today: NaiveDate) -> Result<()> {
    let payment = get(conn, id)?.ok_or(StoreError::NotFound("Payment"))?;
    conn.execute("DELETE FROM payments WHERE id = ?1", [id])?;
    invoices::settle(conn, &payment.invoice_id, true)?;
    invoices::mark_overdue(conn, today)?;
    Ok(())
}

/// How a payment method is shown.
pub fn method_label(method: &str) -> &str {
    crate::pdf::statement::payment_method_label(method)
}
