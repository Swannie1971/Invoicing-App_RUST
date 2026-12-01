//! DN Invoicing's reports on a plain SQLite database, as JSON, for comparison with the
//! original's (tools/js-reports.mjs). Works on a copy: the file given is copied to a temp folder.
//!
//!   cargo run -p inv-infra --example reports_dump -- <invoicing.db> <from> <to> <as-of>

use inv_infra::reports;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join(format!("inv-reports-{}.db", std::process::id()));
    std::fs::copy(&args[0], &tmp).unwrap();
    let conn = inv_infra::db::open_plain(&tmp).unwrap();
    let as_of = chrono::NaiveDate::parse_from_str(&args[3], "%Y-%m-%d").unwrap();
    let (rev, rev_t) = reports::revenue(&conn, &args[1], &args[2]).unwrap();
    let (pro, pro_t) = reports::profit(&conn, &args[1], &args[2]).unwrap();
    let (out, out_t) = reports::outstanding(&conn, as_of).unwrap();
    let rev_json = |r: &reports::RevenueRow| serde_json::json!({"month": r.month, "invoiced": r.invoiced, "credited": r.credited, "netInvoiced": r.net_invoiced, "received": r.received});
    let pro_json = |r: &reports::ProfitRow| serde_json::json!({"month": r.month, "sales": r.sales, "cost": r.cost, "profit": r.profit, "margin": r.margin, "uncosted": r.uncosted});
    let keys = ["current", "days1to30", "days31to60", "days61to90", "over90"];
    let out_json = |c: &reports::Outstanding| {
        let mut m = serde_json::json!({"clientId": c.client_id, "invoices": c.invoices, "oldestDueDate": c.oldest_due_date, "total": c.total});
        for (k, v) in keys.iter().zip(c.ageing) { m[*k] = serde_json::json!(v); }
        m
    };
    println!("{}", serde_json::json!({
        "revenue": {"months": rev.iter().map(rev_json).collect::<Vec<_>>(), "totals": rev_json(&rev_t)},
        "profit": {"months": pro.iter().map(pro_json).collect::<Vec<_>>(), "totals": pro_json(&pro_t)},
        "outstanding": {"clients": out.iter().map(out_json).collect::<Vec<_>>(), "totals": out_json(&out_t)},
    }));
    drop(conn);
    let _ = std::fs::remove_file(&tmp);
}
