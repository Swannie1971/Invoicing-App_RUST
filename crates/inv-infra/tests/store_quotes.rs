//! Quotes (converting in full, deposits and the final invoice) and recurring invoices
//! (schedules, previews and the daily run), through the store.

use chrono::NaiveDate;
use inv_core::invoices::InvoiceStatus;
use inv_core::lines::Line;
use inv_core::money::round_cents;
use inv_core::quotes::{DepositRequest, QuoteStatus};
use inv_core::recurring::Frequency;
use inv_infra::db::{Database, Kdf};
use inv_infra::store::clients::{self, ClientInput};
use inv_infra::store::invoices;
use inv_infra::store::quotes::{self, Convert, QuoteInput};
use inv_infra::store::recurring::{self, RecurringInput};
use inv_infra::store::StoreError;

fn day(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

const TODAY: &str = "2026-11-30";

fn setup() -> (tempfile::TempDir, Database, String) {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, _) = Database::create_with_kdf(&dir.path().join("x.dninv"), "Owner", "pw", Kdf::FAST_FOR_TESTS).unwrap();
    let client = db
        .write(|tx| clients::create(tx, &ClientInput { name: "Jordan".into(), email: "j@example.com".into(), ..Default::default() }))
        .unwrap()
        .id;
    (dir, db, client)
}

fn refused<T: std::fmt::Debug>(r: Result<T, StoreError>) -> String {
    match r {
        Err(StoreError::Refused(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn quote_input(client: &str) -> QuoteInput {
    QuoteInput {
        client_id: client.into(),
        valid_until: "2026-12-30".into(),
        items: vec![Line::item("Install", 1.0, 1000.0), Line::item("Cable", 7.5, 1448.55)],
        tax: 150.0,
        notes: "Thanks".into(),
        site: "Main office".into(),
        ..Default::default()
    }
}

#[test]
fn converting_a_quote_in_full() {
    let (_d, mut db, client) = setup();
    let q = db.write(|tx| quotes::create(tx, &quote_input(&client), day(TODAY))).unwrap();
    assert_eq!((q.number.as_str(), q.status, q.date.as_str()), ("QUO-0001", QuoteStatus::Draft, TODAY));
    assert_eq!(q.subtotal, 1000.0 + 7.5 * 1448.55);

    db.write(|tx| quotes::mark_emailed(tx, &q.id)).unwrap();
    assert_eq!(quotes::get(db.conn(), &q.id).unwrap().unwrap().status, QuoteStatus::Sent);

    let c = db.write(|tx| quotes::convert(tx, &q.id, Convert::Full, day(TODAY))).unwrap();
    assert_eq!((c.invoice_number.as_str(), c.deposit, c.is_final), ("INV-0001", false, false));
    let inv = invoices::get(db.conn(), &c.invoice_id).unwrap().unwrap();
    assert_eq!((inv.status, inv.date.as_str(), inv.due_date.as_str()), (InvoiceStatus::Draft, TODAY, "2026-12-30"));
    assert_eq!(inv.notes, "Thanks\n\nBased on quotation QUO-0001");
    assert_eq!((inv.site.as_str(), inv.items.len(), inv.total), ("Main office", 2, round_cents(q.subtotal + q.tax)));

    let q = quotes::get(db.conn(), &q.id).unwrap().unwrap();
    assert_eq!((q.status, q.converted_invoice_id.as_deref()), (QuoteStatus::Converted, Some(c.invoice_id.as_str())));
    assert_eq!(refused(db.write(|tx| quotes::convert(tx, &q.id, Convert::Full, day(TODAY)))), "Quote has already been converted to an invoice");
    assert_eq!(refused(db.write(|tx| quotes::update(tx, &q.id, &quote_input(&client)))), "Converted quotes cannot be edited");
    assert_eq!(refused(db.write(|tx| quotes::set_status(tx, &q.id, QuoteStatus::Sent))), "Quote has already been converted to an invoice");
}

#[test]
fn deposit_then_final_invoice() {
    let (_d, mut db, client) = setup();
    let q = db.write(|tx| quotes::create(tx, &quote_input(&client), day(TODAY))).unwrap();

    let dep = db.write(|tx| quotes::convert(tx, &q.id, Convert::Deposit(DepositRequest::Percent(50.0)), day(TODAY))).unwrap();
    assert!(dep.deposit);
    let deposit = invoices::get(db.conn(), &dep.invoice_id).unwrap().unwrap();
    assert_eq!(deposit.items[0].description, "Deposit (50%) for quotation QUO-0001");
    assert_eq!(deposit.notes, "Deposit for quotation QUO-0001. The balance will be invoiced when the work is completed.");
    let q2 = quotes::get(db.conn(), &q.id).unwrap().unwrap();
    assert_eq!((q2.status, q2.deposit_invoice_id.as_deref()), (QuoteStatus::Accepted, Some(dep.invoice_id.as_str())));

    // Locked while the deposit exists
    assert_eq!(refused(db.write(|tx| quotes::update(tx, &q.id, &quote_input(&client)))), "A deposit has been invoiced for this quote, so it can no longer be edited");
    assert_eq!(
        refused(db.write(|tx| quotes::convert(tx, &q.id, Convert::Deposit(DepositRequest::Amount(10.0)), day(TODAY)))),
        format!("This quote already has deposit invoice {}", dep.invoice_number)
    );
    // A refused conversion uses up no invoice number
    let fin = db.write(|tx| quotes::convert(tx, &q.id, Convert::Full, day(TODAY))).unwrap();
    assert_eq!(fin.invoice_number, "INV-0002");
    assert!(fin.is_final);
    let final_inv = invoices::get(db.conn(), &fin.invoice_id).unwrap().unwrap();
    let last = final_inv.items.last().unwrap();
    assert_eq!(last.description, format!("Less deposit (invoice {})", dep.invoice_number));
    assert_eq!(last.amount, -deposit.subtotal);
    // Deposit + final = the quote, to the cent (the quote has a half-cent line, see phase 1)
    assert!((round_cents(deposit.total + final_inv.total) - round_cents(q.total)).abs() < 0.0101);
}

#[test]
fn a_deleted_deposit_invoice_is_forgotten() {
    let (_d, mut db, client) = setup();
    let q = db.write(|tx| quotes::create(tx, &quote_input(&client), day(TODAY))).unwrap();
    let dep = db.write(|tx| quotes::convert(tx, &q.id, Convert::Deposit(DepositRequest::Amount(500.0)), day(TODAY))).unwrap();
    db.write(|tx| invoices::delete(tx, &dep.invoice_id)).unwrap();

    // Editable again, and a full conversion has no "Less deposit" line
    db.write(|tx| quotes::update(tx, &q.id, &quote_input(&client))).unwrap();
    let full = db.write(|tx| quotes::convert(tx, &q.id, Convert::Full, day(TODAY))).unwrap();
    assert!(!full.is_final);
    let inv = invoices::get(db.conn(), &full.invoice_id).unwrap().unwrap();
    assert!(inv.items.iter().all(|l| !l.is_discount));
}

#[test]
fn quote_rules() {
    let (_d, mut db, client) = setup();
    let q = db.write(|tx| quotes::create(tx, &quote_input(&client), day(TODAY))).unwrap();
    assert_eq!(refused(db.write(|tx| quotes::create(tx, &QuoteInput { valid_until: String::new(), ..quote_input(&client) }, day(TODAY)))),
        "Client, valid-until date and at least one item are required");
    assert_eq!(refused(db.write(|tx| quotes::set_status(tx, &q.id, QuoteStatus::Converted))), "Invalid status");
    db.write(|tx| quotes::set_status(tx, &q.id, QuoteStatus::Declined)).unwrap();
    assert_eq!(refused(db.write(|tx| quotes::convert(tx, &q.id, Convert::Full, day(TODAY)))), "Declined quotes cannot be converted");
    assert_eq!(
        refused(db.write(|tx| quotes::convert(tx, &q.id, Convert::Deposit(DepositRequest::Percent(100.0)), day(TODAY)))),
        "Declined quotes cannot be converted"
    );
    db.write(|tx| quotes::set_status(tx, &q.id, QuoteStatus::Accepted)).unwrap();
    assert_eq!(
        refused(db.write(|tx| quotes::convert(tx, &q.id, Convert::Deposit(DepositRequest::Percent(100.0)), day(TODAY)))),
        "The deposit percentage must be between 1 and 99"
    );
    db.write(|tx| quotes::delete(tx, &q.id)).unwrap();
    assert!(quotes::all(db.conn()).unwrap().is_empty());
}

fn schedule(client: &str, frequency: Frequency, start: &str) -> RecurringInput {
    RecurringInput {
        client_id: client.into(),
        frequency,
        interval_count: 1,
        start_date: start.into(),
        end_date: String::new(),
        due_days: 14,
        auto_send: false,
        items: vec![Line::item("Monitoring", 1.0, 49.0)],
        tax: 0.0,
        notes: "Monthly monitoring".into(),
        site: String::new(),
    }
}

#[test]
fn recurring_schedules_and_the_daily_run() {
    let (_d, mut db, client) = setup();
    let monthly = db.write(|tx| recurring::create(tx, &schedule(&client, Frequency::Monthly, "2026-01-31"))).unwrap();
    assert!(monthly.id.starts_with("rec_"));
    assert_eq!((monthly.next_invoice_date.as_str(), monthly.client_name.as_str(), monthly.total), ("2026-01-31", "Jordan", 49.0));
    // The original's month steps (Jan 31 + 1 month = Mar 3)
    assert_eq!(recurring::preview_dates(&monthly), ["2026-01-31", "2026-03-03", "2026-04-03", "2026-05-03", "2026-06-03"]);

    // Missed dates catch up one invoice per run
    let made = db.write(|tx| recurring::run_due(tx, day(TODAY))).unwrap();
    assert_eq!(made.len(), 1);
    assert_eq!((made[0].invoice_number.as_str(), made[0].auto_send), ("INV-0001", false));
    let inv = invoices::get(db.conn(), &made[0].invoice_id).unwrap().unwrap();
    assert!(inv.id.starts_with("inv_"));
    assert_eq!((inv.status, inv.date.as_str(), inv.due_date.as_str()), (InvoiceStatus::Draft, TODAY, "2026-12-14"));
    assert_eq!((inv.notes.as_str(), inv.recurring_invoice_id.as_deref()), ("Monthly monitoring", Some(monthly.id.as_str())));
    let r = recurring::get(db.conn(), &monthly.id).unwrap().unwrap();
    assert_eq!((r.next_invoice_date.as_str(), r.last_generated_date.as_deref()), ("2026-03-03", Some(TODAY)));
    assert_eq!(recurring::history(db.conn(), &monthly.id).unwrap().len(), 1);

    // Auto-send: made as a draft and reported, so it can be emailed (then it becomes Sent)
    let weekly = db.write(|tx| recurring::create(tx, &RecurringInput { auto_send: true, ..schedule(&client, Frequency::Weekly, TODAY) })).unwrap();
    let made = db.write(|tx| recurring::run_due(tx, day(TODAY))).unwrap();
    let auto = made.iter().find(|g| g.recurring_id == weekly.id).unwrap();
    assert!(auto.auto_send);
    assert_eq!(invoices::get(db.conn(), &auto.invoice_id).unwrap().unwrap().status, InvoiceStatus::Draft);
    assert_eq!(recurring::get(db.conn(), &weekly.id).unwrap().unwrap().next_invoice_date, "2026-12-07");

    // Paused and ended schedules don't run; "Generate now" always makes a draft
    assert!(!db.write(|tx| recurring::toggle(tx, &weekly.id)).unwrap());
    let ended = db.write(|tx| recurring::create(tx, &RecurringInput { end_date: "2026-11-01".into(), ..schedule(&client, Frequency::Daily, "2026-10-01") })).unwrap();
    let before = invoices::all(db.conn()).unwrap().len();
    let made = db.write(|tx| recurring::run_due(tx, day("2026-12-07"))).unwrap();
    assert!(made.iter().all(|g| g.recurring_id != weekly.id && g.recurring_id != ended.id));
    let now = db.write(|tx| recurring::generate_now(tx, &weekly.id, day(TODAY))).unwrap();
    assert!(!now.auto_send);
    assert_eq!(invoices::get(db.conn(), &now.invoice_id).unwrap().unwrap().status, InvoiceStatus::Draft);
    assert!(invoices::all(db.conn()).unwrap().len() > before);
}

#[test]
fn editing_and_deleting_schedules() {
    let (_d, mut db, client) = setup();
    let r = db.write(|tx| recurring::create(tx, &schedule(&client, Frequency::Monthly, "2026-12-01"))).unwrap();
    let mut change = schedule(&client, Frequency::Quarterly, "2027-01-01");
    change.items = vec![Line::item("Monitoring", 1.0, 59.0), Line::fixed_discount("Loyal", 9.0)];
    change.tax = 7.5;
    let r2 = db.write(|tx| recurring::update(tx, &r.id, &change)).unwrap();
    assert_eq!(r2.frequency, Some(Frequency::Quarterly));
    assert_eq!((r2.subtotal, r2.tax, r2.total), (50.0, 7.5, 57.5));
    assert_eq!(r2.next_invoice_date, "2026-12-01"); // unchanged, as in the original
    assert_eq!(r2.items.len(), 2);
    assert_eq!(refused(db.write(|tx| recurring::create(tx, &RecurringInput { start_date: String::new(), ..change.clone() }))),
        "Client, start date and at least one item are required");

    // Archiving the client pauses it
    db.write(|tx| clients::archive(tx, &client)).unwrap();
    assert!(!recurring::get(db.conn(), &r.id).unwrap().unwrap().is_active);
    db.write(|tx| recurring::delete(tx, &r.id)).unwrap();
    assert!(recurring::all(db.conn()).unwrap().is_empty());
    let lines: i64 = db.conn().query_row("SELECT COUNT(*) FROM recurring_invoice_items", [], |r| r.get(0)).unwrap();
    assert_eq!(lines, 0);
}
