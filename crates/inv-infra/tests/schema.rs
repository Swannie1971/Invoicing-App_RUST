//! The database must match the original Invoicing App's exactly: same tables, same columns in
//! the same order, same types and defaults (tests/fixtures/reference_schema.json, recorded from
//! the original by tools/js-schema.mjs), and opening an existing database must not lose or
//! change anything.

use std::collections::BTreeMap;

use inv_infra::db;
use rusqlite::Connection;
use serde_json::{Value, json};

fn fixture() -> Value {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/reference_schema.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Every table's columns as the fixture records them.
fn schema_of(conn: &Connection) -> BTreeMap<String, Value> {
    let mut tables = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .unwrap();
    let names: Vec<String> = tables.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    names
        .into_iter()
        .map(|t| {
            let mut stmt = conn.prepare(&format!("PRAGMA table_info({t})")).unwrap();
            let cols: Vec<Value> = stmt
                .query_map([], |r| {
                    Ok(json!({
                        "name": r.get::<_, String>(1)?,
                        "type": r.get::<_, String>(2)?,
                        "notnull": r.get::<_, i64>(3)?,
                        "default": r.get::<_, Option<String>>(4)?,
                        "pk": r.get::<_, i64>(5)?,
                    }))
                })
                .unwrap()
                .map(Result::unwrap)
                .collect();
            (t, Value::Array(cols))
        })
        .collect()
}

/// Every row of every table, as text, to show nothing changed.
fn all_data(conn: &Connection) -> BTreeMap<String, Vec<String>> {
    schema_of(conn)
        .keys()
        .map(|t| {
            let mut stmt = conn.prepare(&format!("SELECT * FROM {t} ORDER BY rowid")).unwrap();
            let n = stmt.column_count();
            let rows: Vec<String> = stmt
                .query_map([], |r| {
                    Ok((0..n).map(|i| format!("{:?}", r.get_ref(i).unwrap())).collect::<Vec<_>>().join("|"))
                })
                .unwrap()
                .map(Result::unwrap)
                .collect();
            (t.clone(), rows)
        })
        .collect()
}

#[test]
fn fresh_database_matches_the_original() {
    let dir = tempfile::tempdir().unwrap();
    let conn = db::open_plain(&dir.path().join("data").join("invoicing.db")).unwrap();
    let want = fixture();
    let got = schema_of(&conn);
    let want_tables: Vec<&String> = want["schema"].as_object().unwrap().keys().collect();
    assert_eq!(got.keys().collect::<Vec<_>>(), want_tables);
    for (table, cols) in &got {
        assert_eq!(cols, &want["schema"][table], "columns of {table}");
    }

    // The default business info row
    let mut stmt = conn.prepare("SELECT * FROM business_info WHERE id = 1").unwrap();
    let names: Vec<String> = stmt.column_names().into_iter().map(str::to_string).collect();
    let row = stmt
        .query_row([], |r| {
            Ok(names
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    let v = match r.get_ref(i).unwrap() {
                        rusqlite::types::ValueRef::Null => Value::Null,
                        rusqlite::types::ValueRef::Integer(x) => json!(x),
                        // JSON from JavaScript writes 0.0 as 0
                        rusqlite::types::ValueRef::Real(x) if x.fract() == 0.0 => json!(x as i64),
                        rusqlite::types::ValueRef::Real(x) => json!(x),
                        rusqlite::types::ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
                        rusqlite::types::ValueRef::Blob(_) => Value::Null,
                    };
                    (n.clone(), v)
                })
                .collect::<serde_json::Map<_, _>>())
        })
        .unwrap();
    assert_eq!(Value::Object(row), want["business"]);
    // No login is created (desktop app)
    let users: i64 = conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0)).unwrap();
    assert_eq!(users, 0);
}

#[test]
fn setup_twice_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("invoicing.db");
    let conn = db::open_plain(&path).unwrap();
    let before = (schema_of(&conn), all_data(&conn));
    db::schema::setup(&conn).unwrap();
    assert_eq!((schema_of(&conn), all_data(&conn)), before);
}

#[test]
fn an_old_database_gets_the_new_columns_and_keeps_its_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("invoicing.db");
    {
        // The first version's tables, with some data
        let old = Connection::open(&path).unwrap();
        old.execute_batch(
            "CREATE TABLE clients (id TEXT PRIMARY KEY, name TEXT NOT NULL, email TEXT NOT NULL, company TEXT, address TEXT, phone TEXT, created_at DATETIME DEFAULT CURRENT_TIMESTAMP);
             CREATE TABLE invoices (id TEXT PRIMARY KEY, client_id TEXT NOT NULL, invoice_number TEXT NOT NULL UNIQUE, date TEXT NOT NULL, due_date TEXT NOT NULL, status TEXT DEFAULT 'draft' CHECK(status IN ('draft', 'sent', 'paid', 'overdue')), subtotal REAL NOT NULL, tax REAL DEFAULT 0, total REAL NOT NULL, currency TEXT DEFAULT 'ZAR', notes TEXT, created_at DATETIME DEFAULT CURRENT_TIMESTAMP, FOREIGN KEY (client_id) REFERENCES clients(id) ON DELETE CASCADE);
             CREATE TABLE invoice_items (id TEXT PRIMARY KEY, invoice_id TEXT NOT NULL, description TEXT NOT NULL, quantity REAL NOT NULL, rate REAL NOT NULL, amount REAL NOT NULL, FOREIGN KEY (invoice_id) REFERENCES invoices(id) ON DELETE CASCADE);
             CREATE TABLE business_info (id INTEGER PRIMARY KEY CHECK(id = 1), name TEXT NOT NULL, address TEXT, email TEXT, phone TEXT);
             INSERT INTO business_info VALUES (1, 'Acme', 'Street 1', 'a@b.c', '123');
             INSERT INTO clients (id, name, email) VALUES ('c1', 'Client One', 'c@d.e');
             INSERT INTO invoices (id, client_id, invoice_number, date, due_date, status, subtotal, tax, total) VALUES ('i1', 'c1', 'INV-0001', '2025-01-02', '2025-02-01', 'sent', 100, 15, 115);
             INSERT INTO invoice_items VALUES ('it1', 'i1', 'Work', 1, 100, 100);",
        )
        .unwrap();
    }
    let conn = db::open_plain(&path).unwrap();
    assert_eq!(schema_of(&conn), fixture()["schema"].as_object().unwrap().clone().into_iter().collect());
    let (name, prefix): (String, String) = conn
        .query_row("SELECT name, invoice_prefix FROM business_info WHERE id = 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((name.as_str(), prefix.as_str()), ("Acme", "INV-"));
    let (total, taxable): (f64, i64) = conn
        .query_row("SELECT i.total, it.taxable FROM invoices i JOIN invoice_items it ON it.invoice_id = i.id", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((total, taxable), (115.0, 1)); // existing lines count as taxed, like the original
}

/// The original app's own test database, if it's next to this repo: a copy opens with no
/// change to its tables or data. The original file is only read (copied), never opened.
#[test]
fn a_copy_of_the_original_test_database_opens_unchanged() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Invoice WebApp/data/invoicing.db");
    if !source.exists() {
        eprintln!("skipped: {} not found", source.display());
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("invoicing.db");
    std::fs::copy(&source, &copy).unwrap();
    let before = {
        let c = Connection::open(&copy).unwrap();
        (schema_of(&c), all_data(&c))
    };
    let conn = db::open_plain(&copy).unwrap();
    let after = (schema_of(&conn), all_data(&conn));
    assert_eq!(after.0, before.0, "schema changed");
    assert_eq!(after.1, before.1, "data changed");
    let invoices = after.1.get("invoices").map(Vec::len).unwrap_or(0);
    eprintln!("opened a copy with {invoices} invoices, {} clients", after.1.get("clients").map(Vec::len).unwrap_or(0));
}
