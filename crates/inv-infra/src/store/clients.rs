//! Clients. A client with any history (invoices, quotes, payments, credit notes or recurring
//! invoices) can't be deleted, because the database would delete all of that with them;
//! they're archived instead, which hides them and pauses their recurring invoices.

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{Result, StoreError, new_id, or_null, refused};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Client {
    pub id: String,
    pub name: String,
    pub email: String,
    pub company: String,
    pub address: String,
    pub phone: String,
    pub archived: bool,
    pub created_at: String,
}

/// The fields a client form edits.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClientInput {
    pub name: String,
    pub email: String,
    pub company: String,
    pub address: String,
    pub phone: String,
}

/// How many records belong to a client.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct History {
    pub invoices: i64,
    pub quotes: i64,
    pub payments: i64,
    pub credit_notes: i64,
    pub recurring: i64,
}

impl History {
    pub fn is_empty(&self) -> bool {
        self.invoices + self.quotes + self.payments + self.credit_notes + self.recurring == 0
    }
}

fn from_row(r: &Row) -> rusqlite::Result<Client> {
    Ok(Client {
        id: r.get("id")?,
        name: r.get("name")?,
        email: r.get::<_, Option<String>>("email")?.unwrap_or_default(),
        company: r.get::<_, Option<String>>("company")?.unwrap_or_default(),
        address: r.get::<_, Option<String>>("address")?.unwrap_or_default(),
        phone: r.get::<_, Option<String>>("phone")?.unwrap_or_default(),
        archived: r.get::<_, Option<i64>>("archived")? == Some(1),
        created_at: r.get::<_, Option<String>>("created_at")?.unwrap_or_default(),
    })
}

/// All clients, archived ones included, by name.
pub fn all(conn: &Connection) -> Result<Vec<Client>> {
    let mut stmt = conn.prepare("SELECT * FROM clients ORDER BY name")?;
    let rows = stmt.query_map([], from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<Client>> {
    Ok(conn.query_row("SELECT * FROM clients WHERE id = ?1", [id], from_row).optional()?)
}

fn must_get(conn: &Connection, id: &str) -> Result<Client> {
    get(conn, id)?.ok_or(StoreError::NotFound("Client"))
}

fn check(input: &ClientInput) -> Result<()> {
    if input.name.trim().is_empty() || input.email.trim().is_empty() {
        return refused("Name and email are required");
    }
    Ok(())
}

pub fn create(conn: &Connection, input: &ClientInput) -> Result<Client> {
    check(input)?;
    let id = new_id(conn, "clients")?;
    conn.execute(
        "INSERT INTO clients (id, name, email, company, address, phone) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, input.name, input.email, or_null(&input.company), or_null(&input.address), or_null(&input.phone)],
    )?;
    must_get(conn, &id)
}

pub fn update(conn: &Connection, id: &str, input: &ClientInput) -> Result<Client> {
    must_get(conn, id)?;
    check(input)?;
    conn.execute(
        "UPDATE clients SET name = ?1, email = ?2, company = ?3, address = ?4, phone = ?5 WHERE id = ?6",
        params![input.name, input.email, or_null(&input.company), or_null(&input.address), or_null(&input.phone), id],
    )?;
    must_get(conn, id)
}

pub fn history(conn: &Connection, id: &str) -> Result<History> {
    let count = |sql: &str| -> rusqlite::Result<i64> { conn.query_row(sql, [id], |r| r.get(0)) };
    Ok(History {
        invoices: count("SELECT COUNT(*) FROM invoices WHERE client_id = ?1")?,
        quotes: count("SELECT COUNT(*) FROM quotes WHERE client_id = ?1")?,
        payments: count("SELECT COUNT(*) FROM payments WHERE client_id = ?1")?,
        credit_notes: count("SELECT COUNT(*) FROM credit_notes WHERE client_id = ?1")?,
        recurring: count("SELECT COUNT(*) FROM recurring_invoices WHERE client_id = ?1")?,
    })
}

/// Deletes a client with no history. One with history is refused: archive them instead.
pub fn delete(conn: &Connection, id: &str) -> Result<()> {
    let client = must_get(conn, id)?;
    if !history(conn, id)?.is_empty() {
        return refused(format!(
            "{} has invoices, quotes, payments or recurring invoices, so they can't be deleted. Archive them instead.",
            client.name
        ));
    }
    conn.execute("DELETE FROM clients WHERE id = ?1", [id])?;
    Ok(())
}

/// Archives a client and pauses their active recurring invoices. Returns how many were paused.
pub fn archive(conn: &Connection, id: &str) -> Result<usize> {
    must_get(conn, id)?;
    conn.execute("UPDATE clients SET archived = 1 WHERE id = ?1", [id])?;
    Ok(conn.execute("UPDATE recurring_invoices SET is_active = 0 WHERE client_id = ?1 AND is_active = 1", [id])?)
}

/// Brings an archived client back (their recurring invoices stay paused).
pub fn restore(conn: &Connection, id: &str) -> Result<()> {
    if conn.execute("UPDATE clients SET archived = 0 WHERE id = ?1", [id])? == 0 {
        return Err(StoreError::NotFound("Client"));
    }
    Ok(())
}
