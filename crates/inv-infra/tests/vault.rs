//! The encrypted database file: only the right login (or the recovery key) opens it, nothing
//! readable is left on disk, tampering is detected, and importing the original app's database
//! never changes the original.

use inv_infra::db::{Database, DbError, Kdf, VaultError};

const FAST: Kdf = Kdf::FAST_FOR_TESTS;

fn new_db(dir: &std::path::Path) -> (std::path::PathBuf, Database, String) {
    let path = dir.join("invoicing.dninv");
    let (db, recovery) = Database::create_with_kdf(&path, "Owner", "correct horse battery", FAST).unwrap();
    (path, db, recovery.to_string())
}

fn wrong_login(r: Result<Database, DbError>) -> bool {
    matches!(r, Err(DbError::Vault(VaultError::WrongLogin)))
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn only_the_right_login_opens_it() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut db, _) = new_db(dir.path());
    db.conn().execute("INSERT INTO clients (id, name, email) VALUES ('c1', 'Secret Client Pty', 'boss@secret.example')", []).unwrap();
    db.save().unwrap();
    drop(db);

    assert!(Database::exists(&path));
    let bytes = std::fs::read(&path).unwrap();
    for text in ["Secret Client Pty", "boss@secret.example", "Your Business Name", "CREATE TABLE", "SQLite format"] {
        assert!(!contains(&bytes, text), "{text} is readable in the file");
    }
    assert!(!dir.path().join("invoicing.tmp").exists(), "temporary file left behind");

    assert!(wrong_login(Database::unlock(&path, "Owner", "wrong password")));
    assert!(wrong_login(Database::unlock(&path, "Someone", "correct horse battery")));
    // The username ignores case and surrounding spaces
    let db = Database::unlock(&path, "  owner ", "correct horse battery").unwrap();
    let name: String = db.conn().query_row("SELECT name FROM clients WHERE id = 'c1'", [], |r| r.get(0)).unwrap();
    assert_eq!(name, "Secret Client Pty");
    assert_eq!(db.username(), Some("Owner"));
}

#[test]
fn recovery_key_resets_the_password() {
    let dir = tempfile::tempdir().unwrap();
    let (path, db, recovery) = new_db(dir.path());
    drop(db);

    assert!(wrong_login(Database::unlock_with_recovery_key(&path, "0000-0000-0000-0000-0000-0000-0000-0000")));
    // Typed loosely: lower case, spaces instead of dashes
    let typed = recovery.to_lowercase().replace('-', " ");
    let mut db = Database::unlock_with_recovery_key(&path, &typed).unwrap();
    db.set_login("Owner", "a brand new password").unwrap();
    drop(db);

    assert!(wrong_login(Database::unlock(&path, "Owner", "correct horse battery")));
    let mut db = Database::unlock(&path, "Owner", "a brand new password").unwrap();
    // A new recovery key replaces the old one
    let new_key = db.replace_recovery_key().unwrap().to_string();
    drop(db);
    assert!(wrong_login(Database::unlock_with_recovery_key(&path, &recovery)));
    assert!(Database::unlock_with_recovery_key(&path, &new_key).is_ok());
}

#[test]
fn changing_the_username_and_password() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut db, recovery) = new_db(dir.path());
    assert!(db.check_password("correct horse battery"));
    assert!(!db.check_password("wrong"));
    db.set_login("Office", "second password").unwrap();
    assert!(db.check_password("second password"));
    assert!(!db.check_password("correct horse battery"));
    drop(db);
    assert!(wrong_login(Database::unlock(&path, "Owner", "correct horse battery")));
    assert!(Database::unlock(&path, "office", "second password").is_ok());
    // The recovery key still works after a password change
    assert!(Database::unlock_with_recovery_key(&path, &recovery).is_ok());
}

#[test]
fn tampering_is_detected() {
    let dir = tempfile::tempdir().unwrap();
    let (path, db, _) = new_db(dir.path());
    drop(db);
    let good = std::fs::read(&path).unwrap();

    // A changed byte in the encrypted data
    let mut bad = good.clone();
    let last = bad.len() - 5;
    bad[last] ^= 1;
    std::fs::write(&path, &bad).unwrap();
    assert!(matches!(Database::unlock(&path, "Owner", "correct horse battery"), Err(DbError::Vault(VaultError::Damaged(_)))));

    // Not a DN Invoicing file at all
    std::fs::write(&path, b"SQLite format 3\0 and so on").unwrap();
    assert!(!Database::exists(&path));
    assert!(matches!(Database::unlock(&path, "Owner", "correct horse battery"), Err(DbError::Vault(VaultError::Damaged(_)))));
}

/// Importing a copy of the original app's test database (when it's next to this repo).
#[test]
fn importing_the_original_database_leaves_it_unchanged() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Invoice WebApp/data/invoicing.db");
    if !source.exists() {
        eprintln!("skipped: {} not found", source.display());
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    // Work on a copy, and check the copy isn't changed by importing it
    let original = dir.path().join("old").join("invoicing.db");
    std::fs::create_dir_all(original.parent().unwrap()).unwrap();
    std::fs::copy(&source, &original).unwrap();
    let before = std::fs::read(&original).unwrap();

    let path = dir.path().join("invoicing.dninv");
    let (db, _) = Database::import_plain_with_kdf(&original, &path, "Owner", "pw", FAST).unwrap();
    assert_eq!(std::fs::read(&original).unwrap(), before, "the original was changed");

    let count = |db: &Database, t: &str| -> i64 { db.conn().query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0)).unwrap() };
    let old = rusqlite::Connection::open_with_flags(&original, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    for t in ["clients", "invoices", "invoice_items", "payments", "quotes", "services", "business_info"] {
        let want: i64 = old.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0)).unwrap();
        assert_eq!(count(&db, t), want, "{t}");
    }
    drop(db);
    let db = Database::unlock(&path, "Owner", "pw").unwrap();
    assert!(count(&db, "invoices") > 0);
}

/// How long the real settings take (`cargo test --release -p inv-infra --test vault -- --ignored --nocapture`).
#[test]
#[ignore]
fn unlock_time_with_real_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("invoicing.dninv");
    let t = std::time::Instant::now();
    let (db, _) = Database::create(&path, "Owner", "pw").unwrap();
    eprintln!("create (login + recovery key): {:?}", t.elapsed());
    drop(db);
    let t = std::time::Instant::now();
    Database::unlock(&path, "Owner", "pw").unwrap();
    eprintln!("unlock: {:?}", t.elapsed());
    let t = std::time::Instant::now();
    assert!(Database::unlock(&path, "Owner", "nope").is_err());
    eprintln!("wrong password: {:?}", t.elapsed());
}
