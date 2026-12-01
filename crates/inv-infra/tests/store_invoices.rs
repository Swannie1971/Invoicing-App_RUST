//! Invoices, payments and credit notes through the store, with the original app's rules:
//! numbering, line totals, Paid when covered, reopening, Overdue, and what blocks editing or
//! deleting.

use chrono::NaiveDate;
use inv_core::invoices::InvoiceStatus::{self, *};
use inv_core::lines::Line;
use inv_infra::db::{Database, Kdf};
use inv_infra::store::business;
use inv_infra::store::clients::{self, ClientInput};
use inv_infra::store::credit_notes::{self, CreditInput};
use inv_infra::store::invoices::{self, InvoiceInput};
use inv_infra::store::payments::{self, PaymentInput};
use inv_infra::store::StoreError;

fn day(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

const TODAY: &str = "2026-11-30";

struct Setup {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    db: Database,
    client: String,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("invoicing.dninv");
    let (mut db, _) = Database::create_with_kdf(&path, "Owner", "pw", Kdf::FAST_FOR_TESTS).unwrap();
    let mut info = business::get(db.conn()).unwrap();
    info.currency = "USD".into();
    db.write(|tx| business::save(tx, &info)).unwrap();
    let client = db
        .write(|tx| clients::create(tx, &ClientInput { name: "Jordan".into(), email: "j@example.com".into(), ..Default::default() }))
        .unwrap()
        .id;
    Setup { _dir: dir, path, db, client }
}

fn input(client: &str, due: &str) -> InvoiceInput {
    InvoiceInput {
        client_id: client.into(),
        due_date: due.into(),
        items: vec![Line::item("Camera", 2.0, 100.0), Line::item("Labour", 1.0, 50.0), Line::percent_discount("", 10.0)],
        tax: 20.25,
        ..Default::default()
    }
}

fn refused<T: std::fmt::Debug>(r: Result<T, StoreError>) -> String {
    match r {
        Err(StoreError::Refused(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn status(db: &Database, id: &str) -> InvoiceStatus {
    invoices::get(db.conn(), id).unwrap().unwrap().status
}

fn pay(db: &mut Database, invoice: &str, amount: f64) -> String {
    let p = PaymentInput { invoice_id: invoice.into(), amount, payment_date: "2026-11-20".into(), ..Default::default() };
    db.write(|tx| payments::create(tx, &p, day(TODAY))).unwrap().id
}

fn send(db: &mut Database, id: &str) {
    db.write(|tx| invoices::set_status(tx, id, Sent)).unwrap();
}

#[test]
fn a_new_invoice_is_numbered_and_totalled() {
    let mut s = setup();
    let inv = s.db.write(|tx| invoices::create(tx, &input(&s.client, "2026-12-30"), day(TODAY))).unwrap();
    assert_eq!(inv.number, "INV-0001");
    assert_eq!((inv.status, inv.currency.as_str(), inv.date.as_str()), (Draft, "USD", TODAY));
    assert_eq!(inv.items.len(), 3);
    assert_eq!(inv.items[2].description, "Discount");
    assert_eq!(inv.items[2].amount, -25.0);
    assert_eq!((inv.subtotal, inv.tax, inv.total), (225.0, 20.25, 245.25));

    let second = s.db.write(|tx| invoices::create(tx, &input(&s.client, "2026-12-30"), day(TODAY))).unwrap();
    assert_eq!(second.number, "INV-0002");
    assert_eq!(refused(s.db.write(|tx| invoices::create(tx, &InvoiceInput { due_date: String::new(), ..input(&s.client, "") }, day(TODAY)))),
        "Client, due date and at least one item are required");
    assert_eq!(refused(s.db.write(|tx| invoices::create(tx, &input("nobody", "2026-12-30"), day(TODAY)))), "Choose a client");
    drop(s.db);

    // Still there after locking and unlocking, lines in order
    let db = Database::unlock(&s.path, "Owner", "pw").unwrap();
    let all = invoices::all(db.conn()).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].items.iter().map(|l| l.description.as_str()).collect::<Vec<_>>(), ["Camera", "Labour", "Discount"]);
}

#[test]
fn payments_mark_paid_and_deleting_reopens() {
    let mut s = setup();
    let inv = s.db.write(|tx| invoices::create(tx, &input(&s.client, "2026-11-25"), day(TODAY))).unwrap();
    send(&mut s.db, &inv.id);

    let part = pay(&mut s.db, &inv.id, 100.0);
    assert_eq!(status(&s.db, &inv.id), Sent);
    let b = invoices::with_balance(s.db.conn(), invoices::get(s.db.conn(), &inv.id).unwrap().unwrap()).unwrap();
    assert_eq!((b.amount_paid, b.balance_due), (100.0, 145.25));

    let rest = pay(&mut s.db, &inv.id, 145.25);
    assert_eq!(status(&s.db, &inv.id), Paid);
    let listed = payments::for_invoice(s.db.conn(), &inv.id).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!((listed[0].invoice_number.as_deref(), listed[0].client_name.as_deref()), (Some("INV-0001"), Some("Jordan")));
    assert_eq!(listed[0].method, "bank_transfer");

    // Deleting a payment reopens it; it's past due, so it goes straight to Overdue
    s.db.write(|tx| payments::delete(tx, &rest, day(TODAY))).unwrap();
    assert_eq!(status(&s.db, &inv.id), Overdue);
    s.db.write(|tx| payments::delete(tx, &part, day(TODAY))).unwrap();
    assert_eq!(invoices::with_balance(s.db.conn(), invoices::get(s.db.conn(), &inv.id).unwrap().unwrap()).unwrap().balance_due, 245.25);
}

#[test]
fn overdue_and_emailed() {
    let mut s = setup();
    let late = s.db.write(|tx| invoices::create(tx, &input(&s.client, "2026-11-29"), day(TODAY))).unwrap();
    let draft = s.db.write(|tx| invoices::create(tx, &input(&s.client, "2026-01-01"), day(TODAY))).unwrap();
    let on_time = s.db.write(|tx| invoices::create(tx, &input(&s.client, TODAY), day(TODAY))).unwrap();
    send(&mut s.db, &late.id);
    send(&mut s.db, &on_time.id);

    let marked = s.db.write(|tx| invoices::mark_overdue(tx, day(TODAY))).unwrap();
    assert_eq!(marked, vec![(late.id.clone(), late.number.clone())]);
    assert_eq!((status(&s.db, &late.id), status(&s.db, &draft.id), status(&s.db, &on_time.id)), (Overdue, Draft, Sent));

    // Emailing a draft marks it Sent and records when
    s.db.write(|tx| invoices::mark_emailed(tx, &draft.id)).unwrap();
    let d = invoices::get(s.db.conn(), &draft.id).unwrap().unwrap();
    assert_eq!(d.status, Sent);
    assert!(d.emailed_at.as_deref().is_some_and(|t| t.ends_with('Z') && t.len() == 24));
    s.db.write(|tx| invoices::record_reminder(tx, &late.id)).unwrap();
    assert_eq!(invoices::get(s.db.conn(), &late.id).unwrap().unwrap().reminder_count, 1);
}

#[test]
fn editing_rules() {
    let mut s = setup();
    let inv = s.db.write(|tx| invoices::create(tx, &input(&s.client, "2026-11-01"), day(TODAY))).unwrap();
    send(&mut s.db, &inv.id);
    s.db.write(|tx| invoices::mark_overdue(tx, day(TODAY))).unwrap();

    // Moving the due date into the future makes it current again; number and date stay
    let mut edit = input(&s.client, "2026-12-15");
    edit.items = vec![Line::item("Camera", 3.0, 100.0)];
    edit.tax = 0.0;
    let edited = s.db.write(|tx| invoices::update(tx, &inv.id, &edit, day(TODAY))).unwrap();
    assert_eq!((edited.status, edited.number.as_str(), edited.date.as_str()), (Sent, "INV-0001", TODAY));
    assert_eq!((edited.items.len(), edited.total), (1, 300.0));
    // Saving again replaces the lines rather than adding to them
    let edited = s.db.write(|tx| invoices::update(tx, &inv.id, &edit, day(TODAY))).unwrap();
    assert_eq!(edited.items.len(), 1);

    s.db.write(|tx| invoices::set_status(tx, &inv.id, Paid)).unwrap();
    assert_eq!(refused(s.db.write(|tx| invoices::update(tx, &inv.id, &edit, day(TODAY)))), "Paid invoices cannot be edited");
}

#[test]
fn deleting_rules() {
    let mut s = setup();
    let inv = s.db.write(|tx| invoices::create(tx, &input(&s.client, "2026-12-30"), day(TODAY))).unwrap();
    send(&mut s.db, &inv.id);
    let p = pay(&mut s.db, &inv.id, 50.0);
    assert_eq!(
        refused(s.db.write(|tx| invoices::delete(tx, &inv.id))),
        "Invoice INV-0001 has a payment recorded ($50.00). To delete it, first delete the payment on the Payments tab. To cancel an invoice that was paid, issue a credit note instead."
    );
    s.db.write(|tx| payments::delete(tx, &p, day(TODAY))).unwrap();

    let note = CreditInput { invoice_id: inv.id.clone(), reason: "Returned".into(), items: vec![Line::item("Camera", 1.0, 10.0)], ..Default::default() };
    s.db.write(|tx| credit_notes::create(tx, &note, day(TODAY))).unwrap();
    assert_eq!(refused(s.db.write(|tx| invoices::delete(tx, &inv.id))), "This invoice has credit note CN-0001. Delete it first.");
    assert_eq!(
        refused(s.db.write(|tx| invoices::update(tx, &inv.id, &input(&s.client, "2026-12-30"), day(TODAY)))),
        "This invoice has credit notes, so it can no longer be edited. Delete its credit notes first."
    );

    let other = s.db.write(|tx| invoices::create(tx, &input(&s.client, "2026-12-30"), day(TODAY))).unwrap();
    s.db.write(|tx| invoices::delete(tx, &other.id)).unwrap();
    assert!(invoices::get(s.db.conn(), &other.id).unwrap().is_none());
    let lines: i64 = s.db.conn().query_row("SELECT COUNT(*) FROM invoice_items WHERE invoice_id = ?1", [&other.id], |r| r.get(0)).unwrap();
    assert_eq!(lines, 0);
}

#[test]
fn credit_notes() {
    let mut s = setup();
    let inv = s.db.write(|tx| invoices::create(tx, &input(&s.client, "2026-12-30"), day(TODAY))).unwrap();
    let base = CreditInput { invoice_id: inv.id.clone(), reason: "Returned".into(), ..Default::default() };

    // In the original's order: draft first, then the reason, then the lines
    assert_eq!(refused(s.db.write(|tx| credit_notes::create(tx, &base, day(TODAY)))), "Draft invoices haven't been sent yet. Edit or delete the invoice instead.");
    send(&mut s.db, &inv.id);
    assert_eq!(refused(s.db.write(|tx| credit_notes::create(tx, &CreditInput { reason: " ".into(), ..base.clone() }, day(TODAY)))), "Give a reason for the credit note");
    assert_eq!(refused(s.db.write(|tx| credit_notes::create(tx, &base, day(TODAY)))), "Add the lines to credit, or credit the full invoice");
    let too_much = CreditInput { items: vec![Line::item("Camera", 3.0, 100.0)], ..base.clone() };
    assert_eq!(
        refused(s.db.write(|tx| credit_notes::create(tx, &too_much, day(TODAY)))),
        "That's more than can be credited on invoice INV-0001 (245.25 left after earlier credit notes)"
    );
    assert_eq!(refused(s.db.write(|tx| credit_notes::create(tx, &CreditInput { invoice_id: "x".into(), ..base.clone() }, day(TODAY)))), "Choose the invoice to credit");

    // Part: one camera, with its tax
    let part = CreditInput { items: vec![Line::item("Camera", 1.0, 100.0)], tax: 9.0, ..base.clone() };
    let first = s.db.write(|tx| credit_notes::create(tx, &part, day(TODAY))).unwrap();
    assert_eq!((first.number.as_str(), first.total, first.currency.as_str(), first.date.as_str()), ("CN-0001", 109.0, "USD", TODAY));
    assert_eq!(first.invoice_number.as_deref(), Some("INV-0001"));
    assert_eq!(status(&s.db, &inv.id), Sent);

    // Full, after a part credit: one "Balance of invoice" line for what's left; now covered
    let full = s.db.write(|tx| credit_notes::create(tx, &CreditInput { full: true, ..base.clone() }, day(TODAY))).unwrap();
    assert_eq!(full.items.len(), 1);
    assert_eq!(full.items[0].description, "Balance of invoice INV-0001");
    assert_eq!(full.total, 136.25);
    assert_eq!(status(&s.db, &inv.id), Paid);
    assert_eq!(credit_notes::for_invoice(s.db.conn(), &inv.id).unwrap().len(), 2);

    // Deleting one reopens the invoice; the screen is told whether it had been emailed
    s.db.write(|tx| credit_notes::mark_emailed(tx, &full.id)).unwrap();
    let deleted = s.db.write(|tx| credit_notes::delete(tx, &full.id, day(TODAY))).unwrap();
    assert!(deleted.emailed_at.is_some());
    assert_eq!(status(&s.db, &inv.id), Sent);
}

/// The original app's test database (an imported copy): every invoice, payment and credit note
/// reads, and the balances add up.
#[test]
fn reads_the_original_test_database() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Invoice WebApp/data/invoicing.db");
    if !source.exists() {
        eprintln!("skipped: {} not found", source.display());
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("old.db");
    std::fs::copy(&source, &copy).unwrap();
    let (db, _) = Database::import_plain_with_kdf(&copy, &dir.path().join("x.dninv"), "Owner", "pw", Kdf::FAST_FOR_TESTS).unwrap();
    let all = invoices::all_with_balances(db.conn()).unwrap();
    for b in &all {
        assert!(b.balance_due >= 0.0);
        assert!(!b.invoice.items.is_empty(), "{} has no lines", b.invoice.number);
    }
    let p = payments::all(db.conn()).unwrap();
    let c = credit_notes::all(db.conn()).unwrap();
    eprintln!("{} invoices, {} payments, {} credit notes", all.len(), p.len(), c.len());
}
