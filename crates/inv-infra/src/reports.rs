//! Reports: revenue and profit per month, what each client owes (with ageing), the dashboard
//! figures, and CSV exports. Draft invoices aren't counted anywhere, since they haven't been
//! sent. Amounts are in the business currency. Ported from `src/reports.js` and the report and
//! stats routes in `src/server.js`.

use std::collections::HashMap;

use chrono::NaiveDate;
use inv_core::csv::{Cell, to_csv};
use inv_core::dates::{iso, parse_iso};
use inv_core::money::{js_round, round_cents};
use rusqlite::{Connection, params};

use crate::store::{Result, clients, invoices, services};

/// The dates to report on. Missing (or unreadable) ends default to the earliest record and
/// today; the two are swapped if the wrong way round.
pub fn range(conn: &Connection, from: Option<&str>, to: Option<&str>, today: NaiveDate) -> Result<(String, String)> {
    let valid = |v: Option<&str>| v.filter(|s| s.len() == 10 && parse_iso(s).is_some()).map(str::to_string);
    let end = valid(to).unwrap_or_else(|| iso(today));
    let start = match valid(from) {
        Some(s) => s,
        None => conn
            .query_row(
                "SELECT MIN(d) FROM (
                    SELECT substr(date, 1, 10) AS d FROM invoices WHERE status != 'draft'
                    UNION ALL SELECT substr(payment_date, 1, 10) FROM payments
                    UNION ALL SELECT substr(date, 1, 10) FROM credit_notes)",
                [],
                |r| r.get::<_, Option<String>>(0),
            )?
            .unwrap_or_else(|| end.clone()),
    };
    Ok(if start <= end { (start, end) } else { (end, start) })
}

/// Every month from..to as `YYYY-MM` (at most 20 years).
fn months_between(from: &str, to: &str) -> Vec<String> {
    let mut months = Vec::new();
    let (mut year, mut month): (i32, u32) = (from[..4].parse().unwrap_or(2000), from[5..7].parse().unwrap_or(1));
    let last = &to[..7];
    while months.len() < 240 {
        let key = format!("{year}-{month:02}");
        let done = key.as_str() >= last;
        months.push(key);
        if done {
            break;
        }
        month += 1;
        if month > 12 {
            month = 1;
            year += 1;
        }
    }
    months
}

fn sums_by_month(conn: &Connection, sql: &str, from: &str, to: &str) -> Result<HashMap<String, f64>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![from, to], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<f64>>(1)?.unwrap_or(0.0))))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn get(m: &HashMap<String, f64>, k: &str) -> f64 {
    m.get(k).copied().unwrap_or(0.0)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RevenueRow {
    /// `YYYY-MM`, or "Total"
    pub month: String,
    /// Sent invoices, by invoice date.
    pub invoiced: f64,
    /// Credit notes, by their date.
    pub credited: f64,
    pub net_invoiced: f64,
    /// Payments, by payment date.
    pub received: f64,
}

/// Invoiced, credited and received per month, and the totals.
pub fn revenue(conn: &Connection, from: &str, to: &str) -> Result<(Vec<RevenueRow>, RevenueRow)> {
    let invoiced = sums_by_month(conn, "SELECT substr(date, 1, 7) AS month, SUM(total) FROM invoices WHERE status != 'draft' AND substr(date, 1, 10) BETWEEN ?1 AND ?2 GROUP BY month", from, to)?;
    let credited = sums_by_month(conn, "SELECT substr(date, 1, 7) AS month, SUM(total) FROM credit_notes WHERE substr(date, 1, 10) BETWEEN ?1 AND ?2 GROUP BY month", from, to)?;
    let received = sums_by_month(conn, "SELECT substr(payment_date, 1, 7) AS month, SUM(amount) FROM payments WHERE substr(payment_date, 1, 10) BETWEEN ?1 AND ?2 GROUP BY month", from, to)?;
    let months: Vec<RevenueRow> = months_between(from, to)
        .into_iter()
        .map(|m| {
            let (i, c, r) = (round_cents(get(&invoiced, &m)), round_cents(get(&credited, &m)), round_cents(get(&received, &m)));
            RevenueRow { month: m, invoiced: i, credited: c, net_invoiced: round_cents(i - c), received: r }
        })
        .collect();
    let sum = |f: fn(&RevenueRow) -> f64| round_cents(months.iter().fold(0.0, |s, r| s + f(r)));
    let totals = RevenueRow {
        month: "Total".into(),
        invoiced: sum(|r| r.invoiced),
        credited: sum(|r| r.credited),
        net_invoiced: sum(|r| r.net_invoiced),
        received: sum(|r| r.received),
    };
    Ok((months, totals))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProfitRow {
    pub month: String,
    /// Before tax: sent invoices' subtotals less credit notes' subtotals.
    pub sales: f64,
    /// Quantity x cost of each line, with credited lines' costs taken back off.
    pub cost: f64,
    pub profit: f64,
    /// Profit as % of sales (1 decimal); None when there were no sales.
    pub margin: Option<f64>,
    /// Sales on lines with no cost (counted as costing nothing). Deposit invoices are left out:
    /// the final invoice carries the job's lines and costs.
    pub uncosted: f64,
}

fn margin_of(profit: f64, sales: f64) -> Option<f64> {
    (sales > 0.0).then(|| js_round(profit / sales * 1000.0) / 10.0)
}

/// Profit per month, before tax, and the totals.
pub fn profit(conn: &Connection, from: &str, to: &str) -> Result<(Vec<ProfitRow>, ProfitRow)> {
    let deposit_ids = "SELECT deposit_invoice_id FROM quotes WHERE deposit_invoice_id IS NOT NULL";
    let invoice_sales = sums_by_month(conn, "SELECT substr(date, 1, 7) AS month, SUM(subtotal) FROM invoices WHERE status != 'draft' AND substr(date, 1, 10) BETWEEN ?1 AND ?2 GROUP BY month", from, to)?;
    let credit_sales = sums_by_month(conn, "SELECT substr(date, 1, 7) AS month, SUM(subtotal) FROM credit_notes WHERE substr(date, 1, 10) BETWEEN ?1 AND ?2 GROUP BY month", from, to)?;
    let invoice_cost = sums_by_month(conn,
        "SELECT substr(i.date, 1, 7) AS month, SUM(ii.quantity * ii.cost) FROM invoice_items ii JOIN invoices i ON i.id = ii.invoice_id
         WHERE i.status != 'draft' AND ii.cost IS NOT NULL AND substr(i.date, 1, 10) BETWEEN ?1 AND ?2 GROUP BY month", from, to)?;
    let credit_cost = sums_by_month(conn,
        "SELECT substr(c.date, 1, 7) AS month, SUM(ci.quantity * ci.cost) FROM credit_note_items ci JOIN credit_notes c ON c.id = ci.credit_note_id
         WHERE ci.cost IS NOT NULL AND substr(c.date, 1, 10) BETWEEN ?1 AND ?2 GROUP BY month", from, to)?;
    let uncosted = sums_by_month(conn, &format!(
        "SELECT substr(i.date, 1, 7) AS month, SUM(ii.amount) FROM invoice_items ii JOIN invoices i ON i.id = ii.invoice_id
         WHERE i.status != 'draft' AND ii.cost IS NULL AND COALESCE(ii.is_discount, 0) = 0
           AND i.id NOT IN ({deposit_ids}) AND substr(i.date, 1, 10) BETWEEN ?1 AND ?2 GROUP BY month"), from, to)?;
    let months: Vec<ProfitRow> = months_between(from, to)
        .into_iter()
        .map(|m| {
            let sales = round_cents(get(&invoice_sales, &m) - get(&credit_sales, &m));
            let cost = round_cents(get(&invoice_cost, &m) - get(&credit_cost, &m));
            let profit = round_cents(sales - cost);
            ProfitRow { margin: margin_of(profit, sales), uncosted: round_cents(get(&uncosted, &m)), month: m, sales, cost, profit }
        })
        .collect();
    let sum = |f: fn(&ProfitRow) -> f64| round_cents(months.iter().fold(0.0, |s, r| s + f(r)));
    let (sales, cost, profit_total) = (sum(|r| r.sales), sum(|r| r.cost), sum(|r| r.profit));
    let totals = ProfitRow { month: "Total".into(), sales, cost, profit: profit_total, margin: margin_of(profit_total, sales), uncosted: sum(|r| r.uncosted) };
    Ok((months, totals))
}

/// The ageing columns: not yet due, then 1-30, 31-60, 61-90 and 90+ days overdue.
pub const AGEING: [&str; 5] = ["Not yet due", "1-30 days overdue", "31-60 days overdue", "61-90 days overdue", "90+ days overdue"];

fn bucket(days_overdue: Option<i64>) -> usize {
    match days_overdue {
        Some(d) if d <= 0 => 0,
        Some(d) if d <= 30 => 1,
        Some(d) if d <= 60 => 2,
        Some(d) if d <= 90 => 3,
        _ => 4, // includes an unreadable due date, as in the original
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outstanding {
    pub client_id: String,
    pub name: String,
    pub company: String,
    pub email: String,
    pub invoices: i64,
    /// `YYYY-MM-DD`
    pub oldest_due_date: String,
    pub total: f64,
    /// By `AGEING` column.
    pub ageing: [f64; 5],
}

/// What each client still owes on a date (sent and overdue invoices, less payments and credit
/// notes), split by how late it is; most owed first. Clients owing nothing are left out.
pub fn outstanding(conn: &Connection, as_of: NaiveDate) -> Result<(Vec<Outstanding>, Outstanding)> {
    let mut stmt = conn.prepare(
        "SELECT i.client_id, substr(i.due_date, 1, 10), i.total, c.name, c.company, c.email,
                (SELECT COALESCE(SUM(amount), 0) FROM payments WHERE invoice_id = i.id),
                (SELECT COALESCE(SUM(total), 0) FROM credit_notes WHERE invoice_id = i.id)
         FROM invoices i JOIN clients c ON c.id = i.client_id WHERE i.status IN ('sent', 'overdue')",
    )?;
    type Row = (String, String, f64, String, Option<String>, Option<String>, f64, f64);
    let rows: Vec<Row> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default(), r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))?
        .collect::<rusqlite::Result<_>>()?;

    let mut order: Vec<String> = Vec::new();
    let mut by: HashMap<String, Outstanding> = HashMap::new();
    for (client_id, due, total, name, company, email, paid, credited) in rows {
        let balance = round_cents(total - paid - credited);
        if balance <= 0.0 {
            continue;
        }
        let days = parse_iso(&due).map(|d| (as_of - d).num_days());
        let c = by.entry(client_id.clone()).or_insert_with(|| {
            order.push(client_id.clone());
            Outstanding {
                client_id: client_id.clone(),
                name,
                company: company.unwrap_or_default(),
                email: email.unwrap_or_default(),
                oldest_due_date: due.clone(),
                ..Default::default()
            }
        });
        c.invoices += 1;
        let b = bucket(days);
        c.ageing[b] = round_cents(c.ageing[b] + balance);
        c.total = round_cents(c.total + balance);
        if due < c.oldest_due_date {
            c.oldest_due_date = due;
        }
    }
    let mut list: Vec<Outstanding> = order.into_iter().filter_map(|id| by.remove(&id)).collect();
    list.sort_by(|a, b| b.total.partial_cmp(&a.total).unwrap_or(std::cmp::Ordering::Equal));
    let mut totals = Outstanding { name: "Total".into(), ..Default::default() };
    for c in &list {
        totals.invoices += c.invoices;
        totals.total = round_cents(totals.total + c.total);
        for (t, v) in totals.ageing.iter_mut().zip(c.ageing) {
            *t = round_cents(*t + v);
        }
    }
    Ok((list, totals))
}

/// The dashboard figures (`/api/stats`). Mark overdue invoices first, so the counts are current.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    /// Clients that aren't archived.
    pub clients: usize,
    pub invoices: usize,
    pub draft: usize,
    pub sent: usize,
    pub paid: usize,
    pub overdue: usize,
    /// Money actually received (all payments).
    pub received: f64,
    /// Still owed on sent and overdue invoices.
    pub pending: f64,
}

pub fn stats(conn: &Connection) -> Result<Stats> {
    use inv_core::invoices::InvoiceStatus::*;
    let all = invoices::all_with_balances(conn)?;
    let count = |s| all.iter().filter(|b| b.invoice.status == s).count();
    let received: f64 = conn.query_row("SELECT COALESCE(SUM(amount), 0) FROM payments", [], |r| r.get(0))?;
    Ok(Stats {
        clients: clients::all(conn)?.iter().filter(|c| !c.archived).count(),
        invoices: all.len(),
        draft: count(Draft),
        sent: count(Sent),
        paid: count(Paid),
        overdue: count(Overdue),
        received,
        pending: all.iter().filter(|b| matches!(b.invoice.status, Sent | Overdue)).fold(0.0, |s, b| s + b.balance_due),
    })
}

/// The CSV exports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Export {
    Revenue,
    Profit,
    /// Always as at today.
    Outstanding,
    Invoices,
    Payments,
    CreditNotes,
}

fn text(s: impl Into<String>) -> Cell {
    Cell::text(s)
}

fn opt_text(s: Option<String>) -> Cell {
    Cell::Text(s.filter(|s| !s.is_empty()))
}

/// A CSV export for the dates chosen: (file name, contents).
pub fn export(conn: &Connection, kind: Export, from: &str, to: &str, today: NaiveDate) -> Result<(String, String)> {
    let name = |title: &str| format!("{title}_{from}_to_{to}.csv");
    Ok(match kind {
        Export::Profit => {
            let (months, total) = profit(conn, from, to)?;
            let rows = months.iter().chain([&total]).map(|r| vec![
                text(&r.month), Cell::money(r.sales), Cell::money(r.cost), Cell::money(r.profit),
                Cell::Text(r.margin.map(inv_core::csv::js_number)), Cell::money(r.uncosted),
            ]).collect::<Vec<_>>();
            (name("profit"), to_csv(&["Month", "Sales (before tax)", "Cost", "Profit", "Margin %", "Sales with no cost"], &rows))
        }
        Export::Revenue => {
            let (months, total) = revenue(conn, from, to)?;
            let rows = months.iter().chain([&total]).map(|r| vec![
                text(&r.month), Cell::money(r.invoiced), Cell::money(r.credited), Cell::money(r.net_invoiced), Cell::money(r.received),
            ]).collect::<Vec<_>>();
            (name("revenue"), to_csv(&["Month", "Invoiced", "Credited", "Net invoiced", "Received"], &rows))
        }
        Export::Outstanding => {
            let (list, total) = outstanding(conn, today)?;
            let rows = list.iter().chain([&total]).map(|c| {
                let mut row = vec![text(&c.name), opt_text(Some(c.company.clone())), opt_text(Some(c.email.clone())), Cell::Number(Some(c.invoices as f64))];
                row.extend(c.ageing.iter().map(|v| Cell::money(*v)));
                row.push(Cell::money(c.total));
                row.push(opt_text(Some(c.oldest_due_date.clone())));
                row
            }).collect::<Vec<_>>();
            let mut labels = vec!["Client", "Company", "Email", "Unpaid invoices"];
            labels.extend(AGEING);
            labels.extend(["Total outstanding", "Oldest due date"]);
            (format!("outstanding_{}.csv", iso(today)), to_csv(&labels, &rows))
        }
        Export::Invoices => {
            let mut stmt = conn.prepare(
                "SELECT i.invoice_number, c.name, substr(i.date, 1, 10), substr(i.due_date, 1, 10), i.status, i.subtotal, i.tax, i.total,
                        (SELECT COALESCE(SUM(amount), 0) FROM payments WHERE invoice_id = i.id),
                        (SELECT COALESCE(SUM(total), 0) FROM credit_notes WHERE invoice_id = i.id)
                 FROM invoices i LEFT JOIN clients c ON c.id = i.client_id
                 WHERE substr(i.date, 1, 10) BETWEEN ?1 AND ?2 ORDER BY i.date, i.invoice_number",
            )?;
            let rows = stmt.query_map(params![from, to], |r| {
                let status: String = r.get(4)?;
                let (total, paid, credited): (f64, f64, f64) = (r.get(7)?, r.get(8)?, r.get(9)?);
                // Paid invoices owe nothing, even if marked paid without a payment recorded
                let balance = if status == "paid" || status == "draft" { 0.0 } else { round_cents(total - paid - credited).max(0.0) };
                Ok(vec![
                    text(r.get::<_, String>(0)?), opt_text(r.get(1)?), opt_text(r.get(2)?), opt_text(r.get(3)?), text(status),
                    Cell::Money(r.get(5)?), Cell::Money(r.get(6)?), Cell::money(total), Cell::money(paid), Cell::money(credited), Cell::money(balance),
                ])
            })?.collect::<rusqlite::Result<Vec<_>>>()?;
            (name("invoices"), to_csv(&["Invoice", "Client", "Date", "Due date", "Status", "Subtotal", "Tax", "Total", "Paid", "Credited", "Balance due"], &rows))
        }
        Export::Payments => {
            let mut stmt = conn.prepare(
                "SELECT substr(p.payment_date, 1, 10), i.invoice_number, c.name, p.amount, p.payment_method, p.reference, p.notes
                 FROM payments p LEFT JOIN invoices i ON i.id = p.invoice_id LEFT JOIN clients c ON c.id = p.client_id
                 WHERE substr(p.payment_date, 1, 10) BETWEEN ?1 AND ?2 ORDER BY p.payment_date",
            )?;
            let rows = stmt.query_map(params![from, to], |r| Ok(vec![
                opt_text(r.get(0)?), opt_text(r.get(1)?), opt_text(r.get(2)?), Cell::Money(r.get(3)?), opt_text(r.get(4)?), opt_text(r.get(5)?), opt_text(r.get(6)?),
            ]))?.collect::<rusqlite::Result<Vec<_>>>()?;
            (name("payments"), to_csv(&["Date", "Invoice", "Client", "Amount", "Method", "Reference", "Notes"], &rows))
        }
        Export::CreditNotes => {
            let mut stmt = conn.prepare(
                "SELECT substr(n.date, 1, 10), n.credit_number, i.invoice_number, c.name, n.subtotal, n.tax, n.total, n.reason
                 FROM credit_notes n LEFT JOIN invoices i ON i.id = n.invoice_id LEFT JOIN clients c ON c.id = n.client_id
                 WHERE substr(n.date, 1, 10) BETWEEN ?1 AND ?2 ORDER BY n.date, n.credit_number",
            )?;
            let rows = stmt.query_map(params![from, to], |r| Ok(vec![
                opt_text(r.get(0)?), opt_text(r.get(1)?), opt_text(r.get(2)?), opt_text(r.get(3)?), Cell::Money(r.get(4)?), Cell::Money(r.get(5)?), Cell::Money(r.get(6)?), opt_text(r.get(7)?),
            ]))?.collect::<rusqlite::Result<Vec<_>>>()?;
            (name("credit_notes"), to_csv(&["Date", "Credit note", "Invoice", "Client", "Subtotal", "Tax", "Total", "Reason"], &rows))
        }
    })
}

/// The products and services list as a spreadsheet: (file name, contents).
pub fn services_export(conn: &Connection, today: NaiveDate) -> Result<(String, String)> {
    let rows: Vec<Vec<Cell>> = services::all(conn)?
        .iter()
        .map(|s| vec![
            text(&s.name), opt_text(Some(s.description.clone())), opt_text(Some(s.unit.clone())),
            Cell::Money(s.cost), Cell::money(s.rate), Cell::Number(services::margin(s)),
        ])
        .collect();
    Ok((format!("services_{}.csv", iso(today)), to_csv(&["Name", "Description", "Unit", "Your cost", "Price", "Margin %"], &rows)))
}
