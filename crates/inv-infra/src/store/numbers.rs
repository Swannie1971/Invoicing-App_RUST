//! Document numbers in the database: the prefix and next number live in `business_info`;
//! numbers already used are skipped. The decisions are in `inv_core::numbering`.

use inv_core::numbering::{DocKind, NumberChoice, clean_next, next_free, resolve_number};
use rusqlite::{Connection, OptionalExtension};

use super::{Result, StoreError};

struct Columns {
    table: &'static str,
    column: &'static str,
    prefix: &'static str,
    next: &'static str,
}

fn columns(kind: DocKind) -> Columns {
    match kind {
        DocKind::Invoice => Columns { table: "invoices", column: "invoice_number", prefix: "invoice_prefix", next: "invoice_next_number" },
        DocKind::Quote => Columns { table: "quotes", column: "quote_number", prefix: "quote_prefix", next: "quote_next_number" },
        DocKind::CreditNote => Columns { table: "credit_notes", column: "credit_number", prefix: "credit_prefix", next: "credit_next_number" },
    }
}

fn settings(conn: &Connection, kind: DocKind) -> Result<(String, i64)> {
    let c = columns(kind);
    let row: Option<(Option<String>, Option<f64>)> = conn
        .query_row(&format!("SELECT {}, {} FROM business_info LIMIT 1", c.prefix, c.next), [], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let (prefix, next) = row.unwrap_or((None, None));
    Ok((prefix.unwrap_or_else(|| kind.default_prefix().to_string()), clean_next(next)))
}

pub fn exists(conn: &Connection, kind: DocKind, number: &str) -> Result<bool> {
    let c = columns(kind);
    Ok(conn.query_row(&format!("SELECT 1 FROM {} WHERE {} = ?1", c.table, c.column), [number], |_| Ok(())).optional()?.is_some())
}

/// The next free number, without using it up (shown in a new document's form).
pub fn peek(conn: &Connection, kind: DocKind) -> Result<(String, i64)> {
    let (prefix, next) = settings(conn, kind)?;
    let error = std::cell::RefCell::new(None);
    let found = next_free(&prefix, next, |n| match exists(conn, kind, n) {
        Ok(taken) => taken,
        Err(e) => {
            error.borrow_mut().get_or_insert(e);
            false
        }
    });
    match error.into_inner() {
        Some(e) => Err(e),
        None => Ok(found),
    }
}

/// Takes the next free number and moves the counter past it.
pub fn allocate(conn: &Connection, kind: DocKind) -> Result<String> {
    let (number, sequence) = peek(conn, kind)?;
    conn.execute(&format!("UPDATE business_info SET {} = ?1", columns(kind).next), [sequence + 1])?;
    Ok(number)
}

/// The number for a new document: blank, or the suggested number, takes the next in the
/// sequence; anything else is used as typed if it isn't taken.
pub fn resolve(conn: &Connection, kind: DocKind, requested: &str) -> Result<String> {
    let (suggested, _) = peek(conn, kind)?;
    let choice = resolve_number(kind, requested, &suggested, |n| exists(conn, kind, n).unwrap_or(true));
    match choice.map_err(StoreError::Refused)? {
        NumberChoice::Allocate => allocate(conn, kind),
        NumberChoice::Typed(number) => Ok(number),
    }
}
