//! Reports and exports on made-up data: revenue, profit (with costs, credit notes and a deposit
//! invoice), what clients owe by age, the dashboard figures and the CSV files.

use chrono::NaiveDate;
use inv_core::invoices::InvoiceStatus;
use inv_core::lines::Line;
use inv_core::quotes::DepositRequest;
use inv_infra::db::{Database, Kdf};
use inv_infra::reports::{self, Export};
use inv_infra::store::clients::{self, ClientInput};
use inv_infra::store::credit_notes::{self, CreditInput};
use inv_infra::store::invoices::{self, InvoiceInput};
use inv_infra::store::payments::{self, PaymentInput};
use inv_infra::store::quotes::{self, Convert, QuoteInput};
use inv_infra::store::services::{self, ServiceInput};

fn day(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

fn costed(desc: &str, qty: f64, rate: f64, cost: Option<f64>) -> Line {
    Line { cost, ..Line::item(desc, qty, rate) }
}

/// Two clients and a few months of invoices, payments and credit notes.
fn setup() -> (tempfile::TempDir, Database, String, String) {
    let tmp = tempfile::tempdir().unwrap();
    let (mut db, _) = Database::create_with_kdf(&tmp.path().join("x.dninv"), "Owner", "pw", Kdf::FAST_FOR_TESTS).unwrap();
    let mk = |db: &mut Database, name: &str| {
        db.write(|tx| clients::create(tx, &ClientInput { name: name.into(), email: format!("{name}@example.com"), ..Default::default() })).unwrap().id
    };
    let a = mk(&mut db, "Alpha");
    let b = mk(&mut db, "Beta");
    (tmp, db, a, b)
}

fn invoice(db: &mut Database, client: &str, date: &str, due: &str, items: Vec<Line>, tax: f64, status: InvoiceStatus) -> String {
    let input = InvoiceInput { client_id: client.into(), date: date.into(), due_date: due.into(), items, tax, ..Default::default() };
    let id = db.write(|tx| invoices::create(tx, &input, day(date))).unwrap().id;
    if status != InvoiceStatus::Draft {
        db.write(|tx| invoices::set_status(tx, &id, status)).unwrap();
    }
    id
}

#[test]
fn revenue_and_profit_by_month() {
    let (_t, mut db, a, b) = setup();
    // September: 1000 sales (cost 600) + tax 150; a draft that doesn't count
    let sep = invoice(&mut db, &a, "2026-09-10", "2026-10-10", vec![costed("Camera", 2.0, 500.0, Some(300.0))], 150.0, InvoiceStatus::Sent);
    invoice(&mut db, &a, "2026-09-12", "2026-10-12", vec![Line::item("Draft", 1.0, 999.0)], 0.0, InvoiceStatus::Draft);
    // October: 400 with no cost
    invoice(&mut db, &b, "2026-10-05", "2026-11-05", vec![Line::item("Labour", 4.0, 100.0)], 0.0, InvoiceStatus::Sent);
    // November: one camera credited (sales -500, cost -300) and a payment
    db.write(|tx| credit_notes::create(tx, &CreditInput { invoice_id: sep.clone(), reason: "Returned".into(), items: vec![costed("Camera", 1.0, 500.0, Some(300.0))], tax: 75.0, date: "2026-11-02".into(), ..Default::default() }, day("2026-11-02"))).unwrap();
    db.write(|tx| payments::create(tx, &PaymentInput { invoice_id: sep.clone(), amount: 300.0, payment_date: "2026-11-20".into(), ..Default::default() }, day("2026-11-20"))).unwrap();

    let (from, to) = ("2026-09-01", "2026-11-30");
    let (months, total) = reports::revenue(db.conn(), from, to).unwrap();
    assert_eq!(months.iter().map(|m| m.month.as_str()).collect::<Vec<_>>(), ["2026-09", "2026-10", "2026-11"]);
    assert_eq!((months[0].invoiced, months[1].invoiced, months[2].credited, months[2].received), (1150.0, 400.0, 575.0, 300.0));
    assert_eq!((total.invoiced, total.credited, total.net_invoiced, total.received), (1550.0, 575.0, 975.0, 300.0));

    let (months, total) = reports::profit(db.conn(), from, to).unwrap();
    assert_eq!((months[0].sales, months[0].cost, months[0].profit, months[0].margin), (1000.0, 600.0, 400.0, Some(40.0)));
    assert_eq!((months[1].sales, months[1].cost, months[1].uncosted), (400.0, 0.0, 400.0));
    assert_eq!((months[2].sales, months[2].cost, months[2].profit), (-500.0, -300.0, -200.0));
    assert_eq!(months[2].margin, None);
    assert_eq!((total.sales, total.cost, total.profit, total.margin), (900.0, 300.0, 600.0, Some(66.7)));
}

#[test]
fn deposit_invoices_are_not_counted_as_uncosted() {
    let (_t, mut db, a, _) = setup();
    let q = db.write(|tx| quotes::create(tx, &QuoteInput { client_id: a.clone(), valid_until: "2026-12-30".into(), items: vec![costed("Install", 1.0, 1000.0, Some(400.0))], ..Default::default() }, day("2026-11-01"))).unwrap();
    let dep = db.write(|tx| quotes::convert(tx, &q.id, Convert::Deposit(DepositRequest::Percent(50.0)), day("2026-11-01"))).unwrap();
    db.write(|tx| invoices::set_status(tx, &dep.invoice_id, InvoiceStatus::Sent)).unwrap();
    let (months, _) = reports::profit(db.conn(), "2026-11-01", "2026-11-30").unwrap();
    assert_eq!((months[0].sales, months[0].uncosted), (500.0, 0.0));
}

#[test]
fn what_clients_owe_by_age() {
    let (_t, mut db, a, b) = setup();
    let today = day("2026-11-30");
    invoice(&mut db, &a, "2026-11-01", "2026-12-15", vec![Line::item("x", 1.0, 100.0)], 0.0, InvoiceStatus::Sent); // not yet due
    invoice(&mut db, &a, "2026-10-01", "2026-11-10", vec![Line::item("x", 1.0, 200.0)], 0.0, InvoiceStatus::Overdue); // 20 days
    let part = invoice(&mut db, &a, "2026-07-01", "2026-08-01", vec![Line::item("x", 1.0, 300.0)], 0.0, InvoiceStatus::Overdue); // 121 days
    db.write(|tx| payments::create(tx, &PaymentInput { invoice_id: part.clone(), amount: 50.0, payment_date: "2026-09-01".into(), ..Default::default() }, today)).unwrap();
    invoice(&mut db, &b, "2026-09-01", "2026-10-15", vec![Line::item("x", 1.0, 1000.0)], 0.0, InvoiceStatus::Overdue); // 46 days
    invoice(&mut db, &b, "2026-09-01", "2026-10-01", vec![Line::item("x", 1.0, 80.0)], 0.0, InvoiceStatus::Paid); // not counted

    let (list, total) = reports::outstanding(db.conn(), today).unwrap();
    assert_eq!(list.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Beta", "Alpha"]); // most owed first
    assert_eq!((list[0].total, list[0].ageing), (1000.0, [0.0, 0.0, 1000.0, 0.0, 0.0]));
    assert_eq!((list[1].invoices, list[1].total, list[1].oldest_due_date.as_str()), (3, 550.0, "2026-08-01"));
    assert_eq!(list[1].ageing, [100.0, 200.0, 0.0, 0.0, 250.0]);
    assert_eq!((total.invoices, total.total, total.ageing[4]), (4, 1550.0, 250.0));

    let stats = reports::stats(db.conn()).unwrap();
    assert_eq!((stats.clients, stats.invoices, stats.sent, stats.overdue, stats.paid), (2, 5, 1, 3, 1));
    assert_eq!((stats.received, stats.pending), (50.0, 1550.0));
}

#[test]
fn csv_exports() {
    let (_t, mut db, a, _) = setup();
    let id = invoice(&mut db, &a, "2026-11-01", "2026-12-01", vec![Line::item("Camera", 1.0, 250.0)], 37.5, InvoiceStatus::Sent);
    db.write(|tx| payments::create(tx, &PaymentInput { invoice_id: id.clone(), amount: 100.0, payment_date: "2026-11-05".into(), reference: "=cmd".into(), ..Default::default() }, day("2026-11-05"))).unwrap();
    let today = day("2026-11-30");

    let (name, csv) = reports::export(db.conn(), Export::Invoices, "2026-11-01", "2026-11-30", today).unwrap();
    assert_eq!(name, "invoices_2026-11-01_to_2026-11-30.csv");
    assert!(csv.starts_with('\u{FEFF}'));
    assert_eq!(csv.split("\r\n").nth(1).unwrap(), "INV-0001,Alpha,2026-11-01,2026-12-01,sent,250.00,37.50,287.50,100.00,0.00,187.50");
    let (_, csv) = reports::export(db.conn(), Export::Payments, "2026-11-01", "2026-11-30", today).unwrap();
    assert!(csv.contains("2026-11-05,INV-0001,Alpha,100.00,bank_transfer,'=cmd,"), "formulas are defused");
    let (name, csv) = reports::export(db.conn(), Export::Outstanding, "2026-11-01", "2026-11-30", today).unwrap();
    assert_eq!(name, "outstanding_2026-11-30.csv");
    assert!(csv.contains("Total,,,1,187.50,0.00,0.00,0.00,0.00,187.50,\r\n"));
    let (_, csv) = reports::export(db.conn(), Export::Profit, "2026-11-01", "2026-11-30", today).unwrap();
    assert!(csv.contains("Total,250.00,0.00,250.00,100,250.00"));

    db.write(|tx| services::create(tx, &ServiceInput { name: "Camera".into(), rate: 250.0, cost: Some(150.0), unit: "each".into(), ..Default::default() })).unwrap();
    let (name, csv) = reports::services_export(db.conn(), today).unwrap();
    assert_eq!(name, "services_2026-11-30.csv");
    assert!(csv.contains("Camera,,each,150.00,250.00,40\r\n"));
}

#[test]
fn report_dates_default_sensibly() {
    let (_t, mut db, a, _) = setup();
    let today = day("2026-11-30");
    assert_eq!(reports::range(db.conn(), None, None, today).unwrap(), ("2026-11-30".into(), "2026-11-30".into()));
    invoice(&mut db, &a, "2026-03-04", "2026-04-04", vec![Line::item("x", 1.0, 1.0)], 0.0, InvoiceStatus::Sent);
    assert_eq!(reports::range(db.conn(), None, Some("bad"), today).unwrap(), ("2026-03-04".into(), "2026-11-30".into()));
    assert_eq!(reports::range(db.conn(), Some("2026-12-01"), Some("2026-01-01"), today).unwrap(), ("2026-01-01".into(), "2026-12-01".into()));
}
