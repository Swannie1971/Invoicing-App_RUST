//! The PDF documents, made fresh from the database each time (for viewing, saving and
//! attaching to emails), so they always match the records as they are now.

use std::collections::HashMap;

use chrono::NaiveDate;
use inv_core::dates::iso;
use inv_core::invoices::InvoiceStatus;
use rusqlite::Connection;

use crate::paths::DataDir;
use crate::pdf::{common, invoice as invoice_pdf, price_check, statement};
use crate::store::{Result, StoreError, business, clients, credit_notes, invoices, payments, quotes, refused, services};
use crate::uploads;

/// A finished PDF and the file name to give it.
#[derive(Clone, Debug)]
pub struct Pdf {
    pub bytes: Vec<u8>,
    pub file_name: String,
}

/// The business details for documents, with the logo and background read from the uploads.
pub fn pdf_business(dir: &DataDir, info: &business::BusinessInfo) -> common::Business {
    common::Business {
        name: info.name.clone(),
        address: info.address.clone(),
        email: info.email.clone(),
        phone: info.phone.clone(),
        logo: uploads::read(dir, info.logo.as_deref()),
        background: uploads::read(dir, info.background.as_deref()),
        payment_details: info.payment_details.clone(),
        currency: info.currency.clone(),
        tax_enabled: info.tax_enabled,
        tax_name: info.tax_name.clone(),
        date_format: info.date_format.clone(),
        invoice_pictures: info.invoice_pictures,
        quote_pictures: info.quote_pictures,
    }
}

fn pdf_client(c: &clients::Client) -> common::Client {
    common::Client { name: c.name.clone(), company: c.company.clone(), email: c.email.clone(), address: c.address.clone() }
}

fn client(conn: &Connection, id: &str) -> Result<clients::Client> {
    clients::get(conn, id)?.ok_or(StoreError::NotFound("Client"))
}

/// The pictures of the products on these lines, by service id (`loadServicePictures`).
fn pictures(conn: &Connection, dir: &DataDir, items: &[inv_core::lines::Line]) -> Result<HashMap<String, Vec<u8>>> {
    let mut out = HashMap::new();
    for id in items.iter().filter_map(|l| l.service_id.as_deref()) {
        if out.contains_key(id) {
            continue;
        }
        if let Some(bytes) = services::get(conn, id)?.and_then(|s| uploads::read(dir, s.image.as_deref())) {
            out.insert(id.to_string(), bytes);
        }
    }
    Ok(out)
}

fn data(number: &str, date: &str, second: &str, currency: &str, items: &[inv_core::lines::Line], subtotal: f64, tax: f64, total: f64, status: &str, notes: &str, site: &str) -> invoice_pdf::DocumentData {
    invoice_pdf::DocumentData {
        number: number.into(),
        date: date.into(),
        due_date: second.into(),
        currency: currency.into(),
        items: items.to_vec(),
        subtotal,
        tax,
        total,
        status: status.into(),
        notes: notes.into(),
        site: site.into(),
    }
}

pub fn invoice(conn: &Connection, dir: &DataDir, id: &str) -> Result<Pdf> {
    let inv = invoices::get(conn, id)?.ok_or(StoreError::NotFound("Invoice"))?;
    let c = client(conn, &inv.client_id)?;
    let payment = invoices::payment_status(conn, &inv)?;
    let info = business::get(conn)?;
    let pics = if info.invoice_pictures { pictures(conn, dir, &inv.items)? } else { HashMap::new() };
    let d = data(&inv.number, &inv.date, &inv.due_date, &inv.currency, &inv.items, inv.subtotal, inv.tax, inv.total, inv.status.as_str(), &inv.notes, &inv.site);
    let bytes = invoice_pdf::render(&invoice_pdf::Kind::Invoice { payment: Some(payment) }, &d, &pdf_client(&c), &pdf_business(dir, &info), &pics);
    Ok(Pdf { bytes, file_name: format!("invoice_{}.pdf", inv.number) })
}

pub fn quote(conn: &Connection, dir: &DataDir, id: &str) -> Result<Pdf> {
    let q = quotes::get(conn, id)?.ok_or(StoreError::NotFound("Quote"))?;
    let c = client(conn, &q.client_id)?;
    let info = business::get(conn)?;
    let pics = if info.quote_pictures { pictures(conn, dir, &q.items)? } else { HashMap::new() };
    let d = data(&q.number, &q.date, &q.valid_until, &q.currency, &q.items, q.subtotal, q.tax, q.total, q.status.as_str(), &q.notes, &q.site);
    let bytes = invoice_pdf::render(&invoice_pdf::Kind::Quote, &d, &pdf_client(&c), &pdf_business(dir, &info), &pics);
    Ok(Pdf { bytes, file_name: format!("quote_{}.pdf", q.number) })
}

pub fn credit_note(conn: &Connection, dir: &DataDir, id: &str) -> Result<Pdf> {
    let n = credit_notes::get(conn, id)?.ok_or(StoreError::NotFound("Credit note"))?;
    let c = client(conn, &n.client_id)?;
    let info = business::get(conn)?;
    // The reason is printed as the notes ("Reason: ...")
    let d = data(&n.number, &n.date, "", &n.currency, &n.items, n.subtotal, n.tax, n.total, "", &n.reason, "");
    let kind = invoice_pdf::Kind::CreditNote { for_invoice: n.invoice_number.clone().unwrap_or_default() };
    let bytes = invoice_pdf::render(&kind, &d, &pdf_client(&c), &pdf_business(dir, &info), &HashMap::new());
    Ok(Pdf { bytes, file_name: format!("credit_note_{}.pdf", n.number) })
}

/// What's on a client's statement (`statementFor`): sent invoices (drafts aren't owed yet) and
/// the payments and credit notes on them. Mark overdue invoices first, so statuses are current.
pub struct Statement {
    pub client: clients::Client,
    pub invoices: Vec<invoices::Invoice>,
    pub payments: Vec<payments::Payment>,
    pub credit_notes: Vec<credit_notes::CreditNote>,
    pub balance: f64,
    pub currency: String,
}

pub fn statement_for(conn: &Connection, client_id: &str) -> Result<Statement> {
    let c = client(conn, client_id)?;
    let invs: Vec<invoices::Invoice> = invoices::all(conn)?.into_iter().filter(|i| i.client_id == client_id && i.status != InvoiceStatus::Draft).collect();
    if invs.is_empty() {
        return refused("This client has no sent invoices yet");
    }
    let ids: Vec<&str> = invs.iter().map(|i| i.id.as_str()).collect();
    let pays: Vec<payments::Payment> = payments::for_client(conn, client_id)?.into_iter().filter(|p| ids.contains(&p.invoice_id.as_str())).collect();
    let notes: Vec<credit_notes::CreditNote> = credit_notes::for_client(conn, client_id)?.into_iter().filter(|n| ids.contains(&n.invoice_id.as_str())).collect();
    let balance = inv_core::invoices::statement_balance(
        &invs.iter().map(|i| i.total).collect::<Vec<_>>(),
        &pays.iter().map(|p| p.amount).collect::<Vec<_>>(),
        &notes.iter().map(|n| n.total).collect::<Vec<_>>(),
    );
    let currency = invs.first().map(|i| i.currency.clone()).unwrap_or_else(|| business::currency(conn).unwrap_or_else(|_| "ZAR".into()));
    Ok(Statement { client: c, invoices: invs, payments: pays, credit_notes: notes, balance, currency })
}

/// "Statement - Acme Corp - 2026-10-20.pdf"
pub fn statement_file_name(client_name: &str, today: NaiveDate) -> String {
    let name: String = client_name.chars().filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')).collect();
    let name = name.trim();
    format!("Statement - {} - {}.pdf", if name.is_empty() { "client" } else { name }, iso(today))
}

pub fn statement(conn: &Connection, dir: &DataDir, client_id: &str, today: NaiveDate) -> Result<Pdf> {
    let s = statement_for(conn, client_id)?;
    let info = business::get(conn)?;
    let invs: Vec<statement::StatementInvoice> = s
        .invoices
        .iter()
        .map(|i| statement::StatementInvoice {
            id: i.id.clone(),
            number: i.number.clone(),
            date: i.date.clone(),
            due_date: i.due_date.clone(),
            status: i.status.as_str().into(),
            total: i.total,
            currency: i.currency.clone(),
        })
        .collect();
    let pays: Vec<statement::StatementPayment> = s
        .payments
        .iter()
        .map(|p| statement::StatementPayment {
            invoice_id: p.invoice_id.clone(),
            invoice_number: p.invoice_number.clone(),
            payment_date: p.payment_date.clone(),
            method: p.method.clone(),
            reference: p.reference.clone(),
            amount: p.amount,
        })
        .collect();
    let notes: Vec<statement::StatementCreditNote> = s
        .credit_notes
        .iter()
        .map(|n| statement::StatementCreditNote {
            invoice_id: n.invoice_id.clone(),
            number: n.number.clone(),
            invoice_number: n.invoice_number.clone(),
            date: n.date.clone(),
            total: n.total,
        })
        .collect();
    let bytes = statement::render(&pdf_client(&s.client), &invs, &pays, &notes, &pdf_business(dir, &info), today);
    Ok(Pdf { bytes, file_name: statement_file_name(&s.client.name, today) })
}

/// The supplier price check sheet: every product with its current cost.
pub fn price_check(conn: &Connection, dir: &DataDir, today: NaiveDate) -> Result<Pdf> {
    let info = business::get(conn)?;
    let items: Vec<price_check::PriceItem> = services::all(conn)?
        .into_iter()
        .map(|s| price_check::PriceItem { name: s.name, description: s.description, unit: s.unit, cost: s.cost })
        .collect();
    let bytes = price_check::render(&items, &pdf_business(dir, &info), today);
    Ok(Pdf { bytes, file_name: format!("price_check_{}.pdf", iso(today)) })
}
