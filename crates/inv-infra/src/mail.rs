//! Emailing documents: the draft for each kind (shown in the email form to edit), sending it
//! with a fresh PDF, and the automatic jobs (overdue reminders, recurring auto-send). Ported from
//! the email routes in `src/server.js`.

use chrono::{DateTime, NaiveDate, Utc};
use inv_core::email::{self, Draft, Kind, Templates, check_recipients, days_overdue, days_text, fields, greeting_name};
use inv_core::invoices::InvoiceStatus;
use inv_core::money::format_currency;
use rusqlite::Connection;

use crate::db::Database;
use crate::documents;
use crate::email::{SmtpSettings, send};
use crate::paths::DataDir;
use crate::store::recurring::GeneratedInvoice;
use crate::store::{Result, StoreError, business, clients, credit_notes, invoices, quotes, refused};

const NOT_SET_UP: &str = "Fill in the email settings under Business Info first";

fn templates(conn: &Connection) -> Result<Templates> {
    Ok(Templates::from_json(business::get(conn)?.email_templates.as_deref()))
}

/// The mail settings, if they're filled in.
pub fn settings(conn: &Connection) -> Result<Option<SmtpSettings>> {
    Ok(SmtpSettings::from_business(&business::get(conn)?))
}

fn date_format(conn: &Connection) -> Result<String> {
    Ok(business::get(conn)?.date_format)
}

fn show_date(conn: &Connection, value: &str) -> Result<String> {
    Ok(inv_core::dates::format_stored(value, &date_format(conn)?))
}

fn client(conn: &Connection, id: &str) -> Result<clients::Client> {
    clients::get(conn, id)?.ok_or(StoreError::NotFound("Client"))
}

fn sender(conn: &Connection) -> Result<String> {
    let name = business::get(conn)?.name.trim().to_string();
    Ok(if name.is_empty() { "DN Invoicing".into() } else { name })
}

pub fn invoice_draft(conn: &Connection, id: &str) -> Result<Draft> {
    let inv = invoices::get(conn, id)?.ok_or(StoreError::NotFound("Invoice"))?;
    let c = client(conn, &inv.client_id)?;
    Ok(email::render(Kind::Invoice, &templates(conn)?, &c.email, &[
        ("client", greeting_name(&c.name)),
        ("business", sender(conn)?),
        ("number", inv.number.clone()),
        ("amount", format_currency(inv.total, &inv.currency)),
        ("due_date", show_date(conn, &inv.due_date)?),
        ("site", inv.site.clone()),
    ]))
}

pub fn quote_draft(conn: &Connection, id: &str) -> Result<Draft> {
    let q = quotes::get(conn, id)?.ok_or(StoreError::NotFound("Quote"))?;
    let c = client(conn, &q.client_id)?;
    Ok(email::render(Kind::Quote, &templates(conn)?, &c.email, &[
        ("client", greeting_name(&c.name)),
        ("business", sender(conn)?),
        ("number", q.number.clone()),
        ("amount", format_currency(q.total, &q.currency)),
        ("valid_until", show_date(conn, &q.valid_until)?),
        ("site", q.site.clone()),
    ]))
}

pub fn credit_note_draft(conn: &Connection, id: &str) -> Result<Draft> {
    let n = credit_notes::get(conn, id)?.ok_or(StoreError::NotFound("Credit note"))?;
    let c = client(conn, &n.client_id)?;
    Ok(email::render(Kind::Credit, &templates(conn)?, &c.email, &[
        ("client", greeting_name(&c.name)),
        ("business", sender(conn)?),
        ("number", n.number.clone()),
        ("amount", format_currency(n.total, &n.currency)),
        ("invoice", n.invoice_number.clone().unwrap_or_default()),
        ("reason", n.reason.clone()),
    ]))
}

pub fn statement_draft(conn: &Connection, client_id: &str, today: NaiveDate) -> Result<Draft> {
    let s = documents::statement_for(conn, client_id)?;
    Ok(email::render(Kind::Statement, &templates(conn)?, &s.client.email, &[
        ("client", greeting_name(&s.client.name)),
        ("business", sender(conn)?),
        ("balance", format_currency(s.balance.max(0.0), &s.currency)),
        ("date", inv_core::dates::format_date(today, &date_format(conn)?)),
    ]))
}

/// The reminder for an overdue invoice: the amount still owed and how late it is.
pub fn reminder_draft(conn: &Connection, id: &str, today: NaiveDate) -> Result<Draft> {
    let inv = invoices::get(conn, id)?.ok_or(StoreError::NotFound("Invoice"))?;
    let c = client(conn, &inv.client_id)?;
    let b = invoices::with_balance(conn, inv)?;
    if b.balance_due <= 0.0 {
        return refused("This invoice has been paid in full");
    }
    let inv = b.invoice;
    let due = inv_core::dates::parse_iso(&inv.due_date).unwrap_or(today);
    Ok(email::render(Kind::Reminder, &templates(conn)?, &c.email, &[
        ("client", greeting_name(&c.name)),
        ("business", sender(conn)?),
        ("number", inv.number.clone()),
        ("amount_due", format_currency(b.balance_due, &inv.currency)),
        ("due_date", show_date(conn, &inv.due_date)?),
        ("days_overdue", days_text(days_overdue(due, today))),
    ]))
}

/// What's sent: the draft as it is (None), or the email form's fields (falling back to the
/// draft for a blank subject or message), checked.
fn checked(edited: Option<&Draft>, draft: &Draft) -> Result<Draft> {
    let f = edited.map_or_else(|| draft.clone(), |e| fields(e, draft));
    check_recipients(&f.to, &f.cc).map_err(StoreError::Refused)?;
    Ok(f)
}

fn must_settings(conn: &Connection) -> Result<SmtpSettings> {
    settings(conn)?.ok_or_else(|| StoreError::Refused(NOT_SET_UP.into()))
}

fn deliver(settings: &SmtpSettings, f: &Draft, pdf: &documents::Pdf) -> Result<()> {
    send(settings, f, Some((&pdf.file_name, &pdf.bytes))).map_err(|e| StoreError::Refused(e.0))
}

/// Emails an invoice with a fresh PDF. A draft becomes Sent. Returns the message to show.
pub fn send_invoice(db: &mut Database, dir: &DataDir, id: &str, edited: Option<&Draft>) -> Result<String> {
    let settings = must_settings(db.conn())?;
    let f = checked(edited, &invoice_draft(db.conn(), id)?)?;
    let was_draft = invoices::get(db.conn(), id)?.is_some_and(|i| i.status == InvoiceStatus::Draft);
    let pdf = documents::invoice(db.conn(), dir, id)?;
    deliver(&settings, &f, &pdf)?;
    // Only once it's actually gone: a draft becomes Sent, and the date is recorded
    db.write(|tx| invoices::mark_emailed(tx, id))?;
    Ok(if was_draft { format!("Invoice sent to {} and marked as Sent", f.to) } else { format!("Invoice sent to {}", f.to) })
}

/// Emails a quote. A draft becomes Sent.
pub fn send_quote(db: &mut Database, dir: &DataDir, id: &str, edited: Option<&Draft>) -> Result<String> {
    let settings = must_settings(db.conn())?;
    let f = checked(edited, &quote_draft(db.conn(), id)?)?;
    let pdf = documents::quote(db.conn(), dir, id)?;
    deliver(&settings, &f, &pdf)?;
    db.write(|tx| quotes::mark_emailed(tx, id))?;
    Ok(format!("Quote sent to {}", f.to))
}

pub fn send_credit_note(db: &mut Database, dir: &DataDir, id: &str, edited: Option<&Draft>) -> Result<String> {
    let settings = must_settings(db.conn())?;
    let f = checked(edited, &credit_note_draft(db.conn(), id)?)?;
    let pdf = documents::credit_note(db.conn(), dir, id)?;
    deliver(&settings, &f, &pdf)?;
    db.write(|tx| credit_notes::mark_emailed(tx, id))?;
    Ok(format!("Credit note sent to {}", f.to))
}

pub fn send_statement(db: &mut Database, dir: &DataDir, client_id: &str, edited: Option<&Draft>, today: NaiveDate) -> Result<String> {
    let settings = must_settings(db.conn())?;
    db.write(|tx| invoices::mark_overdue(tx, today))?;
    let f = checked(edited, &statement_draft(db.conn(), client_id, today)?)?;
    let pdf = documents::statement(db.conn(), dir, client_id, today)?;
    deliver(&settings, &f, &pdf)?;
    Ok(format!("Statement sent to {}", f.to))
}

/// Sends one reminder now (the button on an overdue invoice), whatever the reminder settings.
pub fn send_reminder(db: &mut Database, dir: &DataDir, id: &str, edited: Option<&Draft>, today: NaiveDate) -> Result<String> {
    db.write(|tx| invoices::mark_overdue(tx, today))?;
    let inv = invoices::get(db.conn(), id)?.ok_or(StoreError::NotFound("Invoice"))?;
    if inv.status != InvoiceStatus::Overdue {
        return refused("Reminders are only for overdue invoices");
    }
    let settings = must_settings(db.conn())?;
    reminder(db, dir, &settings, id, edited, today)
}

fn reminder(db: &mut Database, dir: &DataDir, settings: &SmtpSettings, id: &str, edited: Option<&Draft>, today: NaiveDate) -> Result<String> {
    let draft = reminder_draft(db.conn(), id, today)?;
    let f = edited.map_or_else(|| draft.clone(), |e| fields(e, &draft));
    if let Err(problem) = check_recipients(&f.to, &f.cc) {
        if f.to.is_empty() {
            let inv = invoices::get(db.conn(), id)?.ok_or(StoreError::NotFound("Invoice"))?;
            let name = client(db.conn(), &inv.client_id).map(|c| c.name).unwrap_or_default();
            return refused(format!("{} has no email address", if name.is_empty() { "This client" } else { name.as_str() }));
        }
        return refused(problem);
    }
    let pdf = documents::invoice(db.conn(), dir, id)?;
    deliver(settings, &f, &pdf)?;
    db.write(|tx| invoices::record_reminder(tx, id))?;
    Ok(format!("Reminder sent to {}", f.to))
}

/// What a reminder run did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReminderRun {
    pub sent: usize,
    /// (invoice number, why)
    pub failed: Vec<(String, String)>,
    /// Why nothing was tried, if so.
    pub skipped: Option<String>,
}

/// Reminds every overdue invoice that's due one, following "every X days" and "at most N".
/// `automatic`: the hourly job, which only runs when automatic reminders are switched on; the
/// "Send due reminders now" button always runs. Clients without an email, or archived, are
/// skipped.
pub fn run_reminders(db: &mut Database, dir: &DataDir, automatic: bool, now: DateTime<Utc>, today: NaiveDate) -> Result<ReminderRun> {
    db.write(|tx| invoices::mark_overdue(tx, today))?;
    let info = business::get(db.conn())?;
    if automatic && !info.reminders_enabled {
        return Ok(ReminderRun { skipped: Some("Automatic reminders are switched off".into()), ..Default::default() });
    }
    let Some(settings) = SmtpSettings::from_business(&info) else {
        return Ok(ReminderRun { skipped: Some("Email settings are not filled in".into()), ..Default::default() });
    };
    let interval = info.reminder_interval_days.max(1);
    let max = info.reminder_max.max(1);
    let due_before = (now - chrono::Duration::days(interval)).format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
    let candidates: Vec<String> = {
        let mut stmt = db.conn().prepare(
            "SELECT id FROM invoices WHERE status = 'overdue' AND COALESCE(reminder_count, 0) < ?1 AND (last_reminder_at IS NULL OR last_reminder_at <= ?2)",
        )?;
        stmt.query_map(rusqlite::params![max, due_before], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
    };
    let mut run = ReminderRun::default();
    for id in candidates {
        let Some(inv) = invoices::get(db.conn(), &id)? else { continue };
        let Some(c) = clients::get(db.conn(), &inv.client_id)? else { continue };
        if c.email.is_empty() || c.archived {
            continue;
        }
        match reminder(db, dir, &settings, &id, None, today) {
            Ok(_) => run.sent += 1,
            Err(e) => run.failed.push((inv.number, e.to_string())),
        }
    }
    Ok(run)
}

/// Emails the invoices recurring schedules made with "Auto-send" on. Each one that's sent
/// becomes Sent; one that can't be sent stays a draft, with the reason returned to show.
pub fn send_auto_recurring(db: &mut Database, dir: &DataDir, made: &[GeneratedInvoice]) -> Vec<(String, std::result::Result<String, String>)> {
    made.iter()
        .filter(|g| g.auto_send)
        .map(|g| {
            let result = send_invoice(db, dir, &g.invoice_id, None)
                .map_err(|e| match &e {
                    StoreError::Refused(why) if why == NOT_SET_UP => "Email settings are not filled in, so it was left as a draft".to_string(),
                    _ => format!("Not sent, left as a draft: {e}"),
                });
            (g.invoice_number.clone(), result)
        })
        .collect()
}
