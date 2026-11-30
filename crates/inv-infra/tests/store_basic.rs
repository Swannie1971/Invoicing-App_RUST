//! Clients, services, business info and document numbers: saved through `Database::write`
//! (so they survive locking and unlocking), with the original app's rules.

use inv_core::numbering::DocKind;
use inv_infra::db::{Database, Kdf};
use inv_infra::store::business::{self, BusinessInfo};
use inv_infra::store::clients::{self, ClientInput};
use inv_infra::store::services::{self, ServiceInput};
use inv_infra::store::{StoreError, numbers};

fn new_db(dir: &std::path::Path) -> (std::path::PathBuf, Database) {
    let path = dir.join("invoicing.dninv");
    let (db, _) = Database::create_with_kdf(&path, "Owner", "pw", Kdf::FAST_FOR_TESTS).unwrap();
    (path, db)
}

fn refused<T: std::fmt::Debug>(r: Result<T, StoreError>) -> String {
    match r {
        Err(StoreError::Refused(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn client(name: &str) -> ClientInput {
    ClientInput { name: name.into(), email: format!("{}@example.com", name.to_lowercase()), ..Default::default() }
}

#[test]
fn clients_are_saved_and_survive_locking() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut db) = new_db(dir.path());
    let zed = db.write(|tx| clients::create(tx, &client("Zed"))).unwrap();
    let amy = db.write(|tx| clients::create(tx, &ClientInput { company: "Amy Co".into(), ..client("Amy") })).unwrap();
    assert_ne!(zed.id, amy.id);
    assert_eq!(amy.company, "Amy Co");
    assert!(!amy.created_at.is_empty());

    let changed = db.write(|tx| clients::update(tx, &zed.id, &ClientInput { phone: "555".into(), ..client("Zed") })).unwrap();
    assert_eq!(changed.phone, "555");
    assert_eq!(refused(db.write(|tx| clients::create(tx, &ClientInput { name: " ".into(), ..client("x") }))), "Name and email are required");
    drop(db);

    let db = Database::unlock(&path, "Owner", "pw").unwrap();
    let all = clients::all(db.conn()).unwrap();
    assert_eq!(all.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Amy", "Zed"]);
    assert_eq!(all[1].phone, "555");
}

#[test]
fn clients_with_history_are_archived_not_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut db) = new_db(dir.path());
    let free = db.write(|tx| clients::create(tx, &client("Free"))).unwrap();
    let busy = db.write(|tx| clients::create(tx, &client("Busy"))).unwrap();
    db.write(|tx| -> Result<(), StoreError> {
        tx.execute(
            "INSERT INTO invoices (id, client_id, invoice_number, date, due_date, subtotal, total) VALUES ('i1', ?1, 'INV-0001', '2026-01-01', '2026-02-01', 10, 10)",
            [&busy.id],
        )?;
        tx.execute(
            "INSERT INTO recurring_invoices (id, client_id, frequency, start_date, next_invoice_date, subtotal, total) VALUES ('r1', ?1, 'monthly', '2026-01-01', '2026-02-01', 10, 10)",
            [&busy.id],
        )?;
        Ok(())
    })
    .unwrap();

    assert_eq!(
        refused(db.write(|tx| clients::delete(tx, &busy.id))),
        "Busy has invoices, quotes, payments or recurring invoices, so they can't be deleted. Archive them instead."
    );
    let history = clients::history(db.conn(), &busy.id).unwrap();
    assert_eq!((history.invoices, history.recurring), (1, 1));

    // Archiving pauses the recurring invoice
    assert_eq!(db.write(|tx| clients::archive(tx, &busy.id)).unwrap(), 1);
    assert!(clients::get(db.conn(), &busy.id).unwrap().unwrap().archived);
    let active: i64 = db.conn().query_row("SELECT is_active FROM recurring_invoices WHERE id = 'r1'", [], |r| r.get(0)).unwrap();
    assert_eq!(active, 0);
    db.write(|tx| clients::restore(tx, &busy.id)).unwrap();
    assert!(!clients::get(db.conn(), &busy.id).unwrap().unwrap().archived);

    db.write(|tx| clients::delete(tx, &free.id)).unwrap();
    assert!(clients::get(db.conn(), &free.id).unwrap().is_none());
    assert!(matches!(db.write(|tx| clients::delete(tx, "nope")), Err(StoreError::NotFound("Client"))));
}

#[test]
fn services_use_the_business_currency() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut db) = new_db(dir.path());
    let mut info = business::get(db.conn()).unwrap();
    info.currency = "USD".into();
    db.write(|tx| business::save(tx, &info)).unwrap();

    let input = ServiceInput { name: "Camera".into(), rate: 250.0, unit: "each".into(), cost: Some(-3.0), ..Default::default() };
    let s = db.write(|tx| services::create(tx, &input)).unwrap();
    assert_eq!((s.currency.as_str(), s.cost, s.unit.as_str()), ("USD", None, "each"));

    let s = db.write(|tx| services::update(tx, &s.id, &ServiceInput { cost: Some(150.0), ..input.clone() })).unwrap();
    assert_eq!(services::margin(&s), Some(40.0));
    assert_eq!(db.write(|tx| services::set_image(tx, &s.id, Some("/uploads/service-1.png"))).unwrap(), None);
    assert_eq!(db.write(|tx| services::set_image(tx, &s.id, Some("/uploads/service-2.png"))).unwrap().as_deref(), Some("/uploads/service-1.png"));
    // Deleting hands back the picture so its file can go too
    assert_eq!(db.write(|tx| services::delete(tx, &s.id)).unwrap().as_deref(), Some("/uploads/service-2.png"));
    assert!(services::all(db.conn()).unwrap().is_empty());
}

#[test]
fn numbers_skip_used_ones_and_follow_the_settings() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut db) = new_db(dir.path());
    assert_eq!(numbers::peek(db.conn(), DocKind::Invoice).unwrap(), ("INV-0001".to_string(), 1));
    assert_eq!(db.write(|tx| numbers::allocate(tx, DocKind::Invoice)).unwrap(), "INV-0001");
    assert_eq!(numbers::peek(db.conn(), DocKind::Invoice).unwrap().0, "INV-0002");

    // INV-0002 typed in by hand on an invoice: skipped
    db.write(|tx| -> Result<(), StoreError> {
        tx.execute("INSERT INTO clients (id, name, email) VALUES ('c', 'C', 'c@x')", [])?;
        tx.execute("INSERT INTO invoices (id, client_id, invoice_number, date, due_date, subtotal, total) VALUES ('i', 'c', 'INV-0002', '2026-01-01', '2026-01-01', 1, 1)", [])?;
        Ok(())
    })
    .unwrap();
    assert_eq!(db.write(|tx| numbers::resolve(tx, DocKind::Invoice, "")).unwrap(), "INV-0003");
    assert_eq!(db.write(|tx| numbers::resolve(tx, DocKind::Invoice, "  CUSTOM-1 ")).unwrap(), "CUSTOM-1");
    assert_eq!(refused(db.write(|tx| numbers::resolve(tx, DocKind::Invoice, "INV-0002"))), "Invoice number INV-0002 is already used");

    let mut info = business::get(db.conn()).unwrap();
    info.quote_prefix = "Q".into();
    info.quote_next_number = 40;
    db.write(|tx| business::save(tx, &info)).unwrap();
    assert_eq!(numbers::peek(db.conn(), DocKind::Quote).unwrap().0, "Q0040");
    assert_eq!(numbers::peek(db.conn(), DocKind::CreditNote).unwrap().0, "CN-0001");
}

#[test]
fn business_info_checks_and_saves() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut db) = new_db(dir.path());
    let info = business::get(db.conn()).unwrap();
    // A new database starts with the original's placeholder details
    assert_eq!((info.name.as_str(), info.address.as_str()), ("Your Business Name", "123 Business Street, City, Country"));
    assert_eq!((info.tax_name.as_str(), info.date_format.as_str(), info.payment_terms_days), ("VAT", "YYYY/MM/DD", 30));

    let bad = |f: &dyn Fn(&mut BusinessInfo)| {
        let mut i = info.clone();
        f(&mut i);
        i
    };
    for (broken, message) in [
        (bad(&|i| i.currency = "EUR".into()), "Unsupported currency"),
        (bad(&|i| i.date_format = "DD.MM.YYYY".into()), "Unknown date format"),
        (bad(&|i| i.payment_terms_days = 400), "Payment terms and quote validity must be whole days, 0 to 365"),
        (bad(&|i| i.credit_next_number = 0), "Next numbers must be whole numbers of 1 or more"),
        (bad(&|i| i.invoice_prefix = "X".repeat(21)), "Number prefixes can be at most 20 characters"),
    ] {
        assert_eq!(refused(db.write(|tx| business::save(tx, &broken))), message);
    }

    let mut good = info.clone();
    good.name = "Sample Security Co".into();
    good.tax_enabled = true;
    good.tax_rate = 8.25;
    good.tax_name = String::new(); // blank becomes VAT
    good.currency = "USD".into();
    good.date_format = "MM/DD/YYYY".into();
    good.reminder_max = 0; // below 1 keeps the saved value
    good.default_invoice_notes = "  Thanks!  ".into();
    db.write(|tx| business::save(tx, &good)).unwrap();
    assert_eq!(db.write(|tx| business::set_logo(tx, Some("/uploads/logo-1.png"))).unwrap(), None);
    drop(db);

    let db = Database::unlock(&path, "Owner", "pw").unwrap();
    let saved = business::get(db.conn()).unwrap();
    assert_eq!(saved.name, "Sample Security Co");
    assert_eq!((saved.tax_enabled, saved.tax_rate, saved.tax_name.as_str()), (true, 8.25, "VAT"));
    assert_eq!((saved.currency.as_str(), saved.date_format.as_str()), ("USD", "MM/DD/YYYY"));
    assert_eq!(saved.reminder_max, 3);
    assert_eq!(saved.default_invoice_notes, "Thanks!");
    assert_eq!(saved.logo.as_deref(), Some("/uploads/logo-1.png"));
    assert_eq!(business::currency(db.conn()).unwrap(), "USD");
}

/// A failed change leaves nothing behind (the transaction is rolled back).
#[test]
fn a_refused_change_keeps_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut db) = new_db(dir.path());
    let r: Result<(), StoreError> = db.write(|tx| {
        clients::create(tx, &client("Half"))?;
        Err(StoreError::Refused("stop".into()))
    });
    assert!(r.is_err());
    assert!(clients::all(db.conn()).unwrap().is_empty());
}

/// The original app's test database (a copy, imported): everything reads without errors.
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
    let info = business::get(db.conn()).unwrap();
    let c = clients::all(db.conn()).unwrap();
    let s = services::all(db.conn()).unwrap();
    // Counts only: real details stay out of test output
    eprintln!("{} clients, {} services, next invoice {}", c.len(), s.len(), numbers::peek(db.conn(), DocKind::Invoice).unwrap().0);
    assert!(!info.name.is_empty());
}
