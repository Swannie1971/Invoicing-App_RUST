//! Recurring invoices: schedules that make an invoice every day/week/month/quarter/year.
//! The dates are worked out by `inv_core::recurring`. Ported from the recurring routes in
//! `src/server.js` and `RecurringInvoiceScheduler.js`.

use chrono::NaiveDate;
use inv_core::dates::{add_days, iso, parse_iso};
use inv_core::lines::{Line, normalise_items, subtotal};
use inv_core::numbering::DocKind;
use inv_core::recurring::{self as rules, Frequency};
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::invoices::{self, Invoice, check_client};
use super::{Result, StoreError, business, new_prefixed_id, numbers, read_items, refused, write_items};

#[derive(Clone, Debug, PartialEq)]
pub struct Recurring {
    pub id: String,
    pub client_id: String,
    pub client_name: String,
    pub frequency: Option<Frequency>,
    pub interval_count: i64,
    pub start_date: String,
    pub end_date: Option<String>,
    pub next_invoice_date: String,
    pub last_generated_date: Option<String>,
    pub due_days: i64,
    pub is_active: bool,
    /// The invoices it makes are emailed to the client (see `GeneratedInvoice::auto_send`).
    pub auto_send: bool,
    pub items: Vec<Line>,
    pub subtotal: f64,
    pub tax: f64,
    pub total: f64,
    pub currency: String,
    pub notes: String,
    pub site: String,
    pub created_at: String,
}

/// What the recurring invoice form saves.
#[derive(Clone, Debug, PartialEq)]
pub struct RecurringInput {
    pub client_id: String,
    pub frequency: Frequency,
    /// Every n days/weeks/... (below 1 counts as 1).
    pub interval_count: i64,
    pub start_date: String,
    pub end_date: String,
    /// Days until each invoice is due (0 counts as 30, as in the original).
    pub due_days: i64,
    pub auto_send: bool,
    pub items: Vec<Line>,
    pub tax: f64,
    pub notes: String,
    pub site: String,
}

/// An invoice a schedule made.
#[derive(Clone, Debug, PartialEq)]
pub struct GeneratedInvoice {
    pub recurring_id: String,
    pub invoice_id: String,
    pub invoice_number: String,
    /// The schedule asked for the invoice to be emailed to the client. It's made as a draft;
    /// the caller emails it and marks it emailed (which makes it Sent), or leaves it a draft and
    /// tells the user if that fails.
    pub auto_send: bool,
}

fn from_row(conn: &Connection, r: &Row) -> rusqlite::Result<Recurring> {
    let id: String = r.get("id")?;
    let items = read_items(conn, "recurring_invoice_items", "recurring_invoice_id", &id).map_err(|e| rusqlite::Error::InvalidParameterName(e.to_string()))?;
    let opt = |c: &str| -> rusqlite::Result<String> { Ok(r.get::<_, Option<String>>(c)?.unwrap_or_default()) };
    Ok(Recurring {
        client_id: r.get("client_id")?,
        client_name: opt("client_name")?,
        frequency: Frequency::parse(&opt("frequency")?),
        interval_count: r.get::<_, Option<i64>>("interval_count")?.unwrap_or(1),
        start_date: opt("start_date")?,
        end_date: r.get::<_, Option<String>>("end_date")?.filter(|s| !s.is_empty()),
        next_invoice_date: opt("next_invoice_date")?,
        last_generated_date: r.get::<_, Option<String>>("last_generated_date")?.filter(|s| !s.is_empty()),
        due_days: r.get::<_, Option<i64>>("due_days")?.unwrap_or(30),
        is_active: r.get::<_, Option<i64>>("is_active")?.unwrap_or(1) != 0,
        auto_send: r.get::<_, Option<i64>>("auto_send")?.unwrap_or(0) != 0,
        items,
        subtotal: r.get::<_, Option<f64>>("subtotal")?.unwrap_or(0.0),
        tax: r.get::<_, Option<f64>>("tax")?.unwrap_or(0.0),
        total: r.get::<_, Option<f64>>("total")?.unwrap_or(0.0),
        currency: r.get::<_, Option<String>>("currency")?.unwrap_or_else(|| "ZAR".into()),
        notes: opt("notes")?,
        site: opt("site")?,
        created_at: opt("created_at")?,
        id,
    })
}

const SELECT: &str = "SELECT ri.*, c.name AS client_name FROM recurring_invoices ri JOIN clients c ON ri.client_id = c.id";

/// All schedules, newest first.
pub fn all(conn: &Connection) -> Result<Vec<Recurring>> {
    let mut stmt = conn.prepare(&format!("{SELECT} ORDER BY ri.created_at DESC"))?;
    let rows = stmt.query_map([], |r| from_row(conn, r))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<Recurring>> {
    Ok(conn.query_row(&format!("{SELECT} WHERE ri.id = ?1"), [id], |r| from_row(conn, r)).optional()?)
}

fn must_get(conn: &Connection, id: &str) -> Result<Recurring> {
    get(conn, id)?.ok_or(StoreError::NotFound("Recurring invoice"))
}

fn check(conn: &Connection, input: &RecurringInput) -> Result<()> {
    if input.client_id.is_empty() || input.start_date.is_empty() || input.items.is_empty() {
        return refused("Client, start date and at least one item are required");
    }
    check_client(conn, &input.client_id)
}

/// The figures as the original saves them: lines recalculated, subtotal = their sum.
fn figures(input: &RecurringInput) -> (Vec<Line>, f64, f64, f64) {
    let items = normalise_items(&input.items);
    let sub = subtotal(&items);
    let tax = if input.tax.is_finite() { input.tax } else { 0.0 };
    (items, sub, tax, sub + tax)
}

fn or_default(v: i64, fallback: i64) -> i64 {
    if v == 0 { fallback } else { v }
}

/// A new schedule; its first invoice is due on the start date.
pub fn create(conn: &Connection, input: &RecurringInput) -> Result<Recurring> {
    check(conn, input)?;
    let (items, sub, tax, total) = figures(input);
    let id = new_prefixed_id(conn, "recurring_invoices", "rec_")?;
    conn.execute(
        "INSERT INTO recurring_invoices (id, client_id, frequency, interval_count, start_date, end_date, next_invoice_date, due_days, auto_send, subtotal, tax, total, currency, notes, site)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?5, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            id,
            input.client_id,
            input.frequency.as_str(),
            or_default(input.interval_count, 1),
            input.start_date,
            Some(&input.end_date).filter(|e| !e.is_empty()),
            or_default(input.due_days, 30),
            input.auto_send as i64,
            sub,
            tax,
            total,
            business::currency(conn)?,
            Some(&input.notes).filter(|n| !n.is_empty()),
            Some(input.site.trim().chars().take(500).collect::<String>()).filter(|s| !s.is_empty()),
        ],
    )?;
    write_items(conn, "recurring_invoice_items", "recurring_invoice_id", &id, &format!("recitem_{id}"), &items)?;
    must_get(conn, &id)
}

/// Updates a schedule. Its client and next invoice date stay as they were (as in the original).
pub fn update(conn: &Connection, id: &str, input: &RecurringInput) -> Result<Recurring> {
    must_get(conn, id)?;
    check(conn, input)?;
    let (items, sub, tax, total) = figures(input);
    conn.execute(
        "UPDATE recurring_invoices SET frequency = ?1, interval_count = ?2, start_date = ?3, end_date = ?4,
            due_days = ?5, auto_send = ?6, subtotal = ?7, tax = ?8, total = ?9, currency = ?10, notes = ?11, site = ?12
         WHERE id = ?13",
        params![
            input.frequency.as_str(),
            or_default(input.interval_count, 1),
            input.start_date,
            Some(&input.end_date).filter(|e| !e.is_empty()),
            or_default(input.due_days, 30),
            input.auto_send as i64,
            sub,
            tax,
            total,
            business::currency(conn)?,
            Some(&input.notes).filter(|n| !n.is_empty()),
            Some(input.site.trim().chars().take(500).collect::<String>()).filter(|s| !s.is_empty()),
            id,
        ],
    )?;
    conn.execute("DELETE FROM recurring_invoice_items WHERE recurring_invoice_id = ?1", [id])?;
    let prefix = format!("recitem_{id}_{}", chrono::Utc::now().timestamp_millis());
    write_items(conn, "recurring_invoice_items", "recurring_invoice_id", id, &prefix, &items)?;
    must_get(conn, id)
}

/// Deletes a schedule (its lines go with it; invoices it made stay).
pub fn delete(conn: &Connection, id: &str) -> Result<()> {
    must_get(conn, id)?;
    conn.execute("DELETE FROM recurring_invoice_items WHERE recurring_invoice_id = ?1", [id])?;
    conn.execute("DELETE FROM recurring_invoices WHERE id = ?1", [id])?;
    Ok(())
}

/// Pauses or resumes a schedule. Returns whether it's now active.
pub fn toggle(conn: &Connection, id: &str) -> Result<bool> {
    let r = must_get(conn, id)?;
    conn.execute("UPDATE recurring_invoices SET is_active = ?1 WHERE id = ?2", params![(!r.is_active) as i64, id])?;
    Ok(!r.is_active)
}

/// The next (up to) five invoice dates, stopping at the end date.
pub fn preview_dates(r: &Recurring) -> Vec<String> {
    let mut dates = Vec::new();
    let Some(mut current) = parse_iso(&r.next_invoice_date) else { return dates };
    let end = r.end_date.as_deref().and_then(parse_iso);
    for _ in 0..5 {
        if end.is_some_and(|e| current > e) {
            break;
        }
        dates.push(iso(current));
        let next = rules::next_date(current, r.frequency, r.interval_count);
        if next == current {
            break;
        }
        current = next;
    }
    dates
}

/// The invoices a schedule made, newest first.
pub fn history(conn: &Connection, id: &str) -> Result<Vec<Invoice>> {
    let mut stmt = conn.prepare("SELECT id FROM invoices WHERE recurring_invoice_id = ?1 ORDER BY date DESC")?;
    let ids: Vec<String> = stmt.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    ids.iter().filter_map(|i| invoices::get(conn, i).transpose()).collect()
}

/// Makes the schedule's next invoice now, dated today, and moves the schedule on one step
/// from its scheduled date. `scheduled`: made by the daily run (auto-send applies); otherwise
/// "Generate now", which always makes a draft.
fn generate(conn: &Connection, r: &Recurring, today: NaiveDate, scheduled: bool) -> Result<GeneratedInvoice> {
    let auto_send = scheduled && r.auto_send;
    let invoice = Invoice {
        id: new_prefixed_id(conn, "invoices", "inv_")?,
        client_id: r.client_id.clone(),
        number: numbers::allocate(conn, DocKind::Invoice)?,
        date: iso(today),
        due_date: iso(add_days(today, r.due_days)),
        currency: business::currency(conn)?,
        items: r.items.clone(),
        subtotal: r.subtotal,
        tax: r.tax,
        total: r.total,
        // Always a draft: auto-send invoices become Sent only once they're really emailed
        // (deliberate difference: the original marked them Sent without emailing them)
        status: inv_core::invoices::InvoiceStatus::Draft,
        notes: r.notes.clone(),
        site: r.site.clone(),
        created_at: String::new(),
        last_reminder_at: None,
        reminder_count: 0,
        emailed_at: None,
        recurring_invoice_id: Some(r.id.clone()),
    };
    invoices::insert(conn, &invoice)?;
    let next = parse_iso(&r.next_invoice_date).map(|d| iso(rules::next_date(d, r.frequency, r.interval_count))).unwrap_or_else(|| r.next_invoice_date.clone());
    conn.execute(
        "UPDATE recurring_invoices SET next_invoice_date = ?1, last_generated_date = ?2 WHERE id = ?3",
        params![next, iso(today), r.id],
    )?;
    Ok(GeneratedInvoice { recurring_id: r.id.clone(), invoice_id: invoice.id, invoice_number: invoice.number, auto_send })
}

/// "Generate now" for one schedule: a draft invoice, whatever its next date.
pub fn generate_now(conn: &Connection, id: &str, today: NaiveDate) -> Result<GeneratedInvoice> {
    let r = must_get(conn, id)?;
    generate(conn, &r, today, false)
}

/// The daily run: one invoice for every active schedule whose next date has come (and that
/// hasn't ended). A schedule that missed several dates catches up one invoice per run.
pub fn run_due(conn: &Connection, today: NaiveDate) -> Result<Vec<GeneratedInvoice>> {
    let today_s = iso(today);
    let due: Vec<Recurring> = all(conn)?
        .into_iter()
        .filter(|r| rules::is_due(r.is_active, &r.next_invoice_date, r.end_date.as_deref(), &today_s))
        .collect();
    due.iter().map(|r| generate(conn, r, today, true)).collect()
}
