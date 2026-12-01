//! Reading and saving records, with the rules the original app's server enforces.
//! A port of `src/storage/SQLiteStore.js` and the matching routes in `src/server.js`.
//!
//! Reads take a `&Connection` (`Database::conn`). Changes take the transaction given by
//! `Database::write`, which saves the encrypted file afterwards:
//!
//! ```ignore
//! let client = db.write(|tx| clients::create(tx, &new_client))?;
//! ```

pub mod business;
pub mod clients;
pub mod credit_notes;
pub mod invoices;
pub mod numbers;
pub mod payments;
pub mod quotes;
pub mod recurring;
pub mod services;

use inv_core::lines::{Line, clean_cost, clean_unit};
use rusqlite::{Connection, OptionalExtension, params};

use crate::db::DbError;

/// Why a change was refused or failed. `Refused` messages are meant for the user, word for
/// word as the original app shows them.
#[derive(Debug)]
pub enum StoreError {
    /// The record doesn't exist (any more).
    NotFound(&'static str),
    /// Not allowed by the rules, with the message to show.
    Refused(String),
    Db(DbError),
    /// Reading or writing a file failed.
    Io(std::io::Error),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::NotFound(what) => write!(f, "{what} not found"),
            StoreError::Refused(why) => write!(f, "{why}"),
            StoreError::Db(e) => write!(f, "{e}"),
            StoreError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<DbError> for StoreError {
    fn from(e: DbError) -> Self {
        StoreError::Db(e)
    }
}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        StoreError::Io(e)
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError::Db(DbError::Sql(e))
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

pub(crate) fn refused<T>(why: impl Into<String>) -> Result<T> {
    Err(StoreError::Refused(why.into()))
}

/// A new id for `table`, in the original's style (the time in milliseconds), moved on by one
/// if it's taken (two records made within the same millisecond).
pub(crate) fn new_id(conn: &Connection, table: &str) -> Result<String> {
    new_prefixed_id(conn, table, "")
}

/// `new_id` with a prefix, e.g. `rec_1764500000000` for recurring invoices.
pub(crate) fn new_prefixed_id(conn: &Connection, table: &str, prefix: &str) -> Result<String> {
    let mut n = chrono::Utc::now().timestamp_millis();
    loop {
        let id = format!("{prefix}{n}");
        let taken = conn.query_row(&format!("SELECT 1 FROM {table} WHERE id = ?1"), [&id], |_| Ok(())).optional()?.is_some();
        if !taken {
            return Ok(id);
        }
        n += 1;
    }
}

/// Text that's stored as NULL when blank (`value || null`).
pub(crate) fn or_null(s: &str) -> Option<&str> {
    if s.is_empty() { None } else { Some(s) }
}

/// The lines of a document, in the order they were saved (`itemFlags`).
pub(crate) fn read_items(conn: &Connection, table: &str, owner_column: &str, owner_id: &str) -> Result<Vec<Line>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT description, quantity, rate, amount, service_id, taxable, is_discount, discount_percent, unit, cost
         FROM {table} WHERE {owner_column} = ?1 ORDER BY rowid"
    ))?;
    let rows = stmt.query_map([owner_id], |r| {
        Ok(Line {
            description: r.get(0)?,
            quantity: r.get(1)?,
            rate: r.get(2)?,
            amount: r.get(3)?,
            service_id: r.get::<_, Option<String>>(4)?.filter(|s| !s.is_empty()),
            taxable: r.get::<_, Option<i64>>(5)?.is_none_or(|t| t != 0),
            is_discount: r.get::<_, Option<i64>>(6)?.is_some_and(|t| t != 0),
            discount_percent: r.get(7)?,
            unit: r.get::<_, Option<String>>(8)?.filter(|s| !s.is_empty()),
            cost: r.get(9)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Saves a document's lines (`itemExtras`). Ids are `<id_prefix>_<index>`, as in the original.
pub(crate) fn write_items(conn: &Connection, table: &str, owner_column: &str, owner_id: &str, id_prefix: &str, items: &[Line]) -> Result<()> {
    let mut stmt = conn.prepare(&format!(
        "INSERT INTO {table} (id, {owner_column}, description, quantity, rate, amount, service_id, taxable, is_discount, discount_percent, unit, cost)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)"
    ))?;
    for (index, item) in items.iter().enumerate() {
        let (percent, unit, cost) = if item.is_discount {
            (item.discount_percent, None, None)
        } else {
            (None, clean_unit(item.unit.as_deref()), clean_cost(item.cost))
        };
        stmt.execute(params![
            format!("{id_prefix}_{index}"),
            owner_id,
            item.description,
            item.quantity,
            item.rate,
            item.amount,
            item.service_id.as_deref().filter(|s| !s.is_empty()),
            item.taxable as i64,
            item.is_discount as i64,
            percent,
            unit,
            cost,
        ])?;
    }
    Ok(())
}
