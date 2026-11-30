//! Products and services: the price list lines are picked from. A line copies the service's
//! price, unit and cost when it's added, so later changes here don't alter saved documents.

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{Result, StoreError, business, new_id, or_null};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Service {
    pub id: String,
    pub name: String,
    pub description: String,
    /// The selling price (`rate` in the database, `defaultRate` in the original's code).
    pub rate: f64,
    pub currency: String,
    pub unit: String,
    /// What one unit costs the business; None = unknown.
    pub cost: Option<f64>,
    /// The picture, as stored: `/uploads/<file>`.
    pub image: Option<String>,
    pub created_at: String,
}

/// The fields a service form edits (the picture is changed separately).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServiceInput {
    pub name: String,
    pub description: String,
    pub rate: f64,
    pub unit: String,
    pub cost: Option<f64>,
}

fn from_row(r: &Row) -> rusqlite::Result<Service> {
    Ok(Service {
        id: r.get("id")?,
        name: r.get("name")?,
        description: r.get::<_, Option<String>>("description")?.unwrap_or_default(),
        rate: r.get::<_, Option<f64>>("rate")?.unwrap_or(0.0),
        currency: r.get::<_, Option<String>>("currency")?.unwrap_or_else(|| "ZAR".into()),
        unit: r.get::<_, Option<String>>("unit")?.unwrap_or_default(),
        cost: r.get("cost")?,
        image: r.get::<_, Option<String>>("image")?.filter(|s| !s.is_empty()),
        created_at: r.get::<_, Option<String>>("created_at")?.unwrap_or_default(),
    })
}

pub fn all(conn: &Connection) -> Result<Vec<Service>> {
    let mut stmt = conn.prepare("SELECT * FROM services ORDER BY name")?;
    let rows = stmt.query_map([], from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<Service>> {
    Ok(conn.query_row("SELECT * FROM services WHERE id = ?1", [id], from_row).optional()?)
}

fn must_get(conn: &Connection, id: &str) -> Result<Service> {
    get(conn, id)?.ok_or(StoreError::NotFound("Service"))
}

/// A price that's not a number counts as 0; a cost below 0 or not a number is unknown.
fn clean(input: &ServiceInput) -> (f64, Option<f64>) {
    let rate = if input.rate.is_finite() { input.rate } else { 0.0 };
    (rate, input.cost.filter(|c| c.is_finite() && *c >= 0.0))
}

/// A new service, in the business's currency.
pub fn create(conn: &Connection, input: &ServiceInput) -> Result<Service> {
    if input.name.trim().is_empty() {
        return super::refused("The name is required");
    }
    let id = new_id(conn, "services")?;
    let currency = business::currency(conn)?;
    let (rate, cost) = clean(input);
    conn.execute(
        "INSERT INTO services (id, name, description, rate, currency, unit, cost) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![id, input.name, or_null(&input.description), rate, currency, or_null(&input.unit), cost],
    )?;
    must_get(conn, &id)
}

/// Updates a service (its currency follows the business's). The picture is left alone.
pub fn update(conn: &Connection, id: &str, input: &ServiceInput) -> Result<Service> {
    must_get(conn, id)?;
    if input.name.trim().is_empty() {
        return super::refused("The name is required");
    }
    let currency = business::currency(conn)?;
    let (rate, cost) = clean(input);
    conn.execute(
        "UPDATE services SET name = ?1, description = ?2, rate = ?3, currency = ?4, unit = ?5, cost = ?6 WHERE id = ?7",
        params![input.name, or_null(&input.description), rate, currency, or_null(&input.unit), cost, id],
    )?;
    must_get(conn, id)
}

/// Sets (Some) or removes (None) the picture. Returns the previous one, so its file can be
/// deleted.
pub fn set_image(conn: &Connection, id: &str, image: Option<&str>) -> Result<Option<String>> {
    let before = must_get(conn, id)?;
    conn.execute("UPDATE services SET image = ?1 WHERE id = ?2", params![image, id])?;
    Ok(before.image)
}

/// Deletes a service (documents keep their copies of its lines). Returns its picture, so the
/// file can be deleted.
pub fn delete(conn: &Connection, id: &str) -> Result<Option<String>> {
    let service = must_get(conn, id)?;
    conn.execute("DELETE FROM services WHERE id = ?1", [id])?;
    Ok(service.image)
}

/// Margin on the selling price in % with one decimal (the price list export), if known.
pub fn margin(service: &Service) -> Option<f64> {
    let cost = service.cost?;
    (service.rate > 0.0).then(|| inv_core::money::js_round((service.rate - cost) / service.rate * 1000.0) / 10.0)
}
