//! The database schema: the same tables and columns as the original Invoicing App, so an
//! existing `invoicing.db` opens as it is, and a database DN Invoicing creates can still be
//! opened by the original.
//!
//! `setup` is a port of `src/database/sqlite-setup.js`: it creates the tables that are missing
//! and adds the columns that are missing, in the same order and with the same definitions.
//! It never drops or changes anything, so it is safe to run on every start.

use rusqlite::{Connection, OptionalExtension};

/// Columns each kind of line item has (`invoice_items`, `quote_items`, ...), added over time.
const ITEM_TABLES: [&str; 4] = ["invoice_items", "quote_items", "recurring_invoice_items", "credit_note_items"];

/// `ALTER TABLE <table> ADD COLUMN <definition>`, unless the column is already there.
fn add_column(db: &Connection, table: &str, definition: &str) -> rusqlite::Result<()> {
    let name = definition.split_whitespace().next().unwrap_or(definition);
    let exists: bool = db
        .prepare(&format!("SELECT 1 FROM pragma_table_info('{table}') WHERE name = ?1"))?
        .exists([name])?;
    if !exists {
        db.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {definition}"))?;
    }
    Ok(())
}

/// Creates any missing tables and columns, and the default business info row.
///
/// One difference from the original: it doesn't create the web app's default `admin` login.
/// DN Invoicing is a desktop app with no login; the `users` table is still created (and left
/// alone), so the database stays usable by the original app.
pub fn setup(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS clients (
      id TEXT PRIMARY KEY,
      name TEXT NOT NULL,
      email TEXT NOT NULL,
      company TEXT,
      address TEXT,
      phone TEXT,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    );
    CREATE TABLE IF NOT EXISTS invoices (
      id TEXT PRIMARY KEY,
      client_id TEXT NOT NULL,
      invoice_number TEXT NOT NULL UNIQUE,
      date TEXT NOT NULL,
      due_date TEXT NOT NULL,
      status TEXT DEFAULT 'draft' CHECK(status IN ('draft', 'sent', 'paid', 'overdue')),
      subtotal REAL NOT NULL,
      tax REAL DEFAULT 0,
      total REAL NOT NULL,
      currency TEXT DEFAULT 'ZAR',
      notes TEXT,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      FOREIGN KEY (client_id) REFERENCES clients(id) ON DELETE CASCADE
    );
    CREATE TABLE IF NOT EXISTS invoice_items (
      id TEXT PRIMARY KEY,
      invoice_id TEXT NOT NULL,
      description TEXT NOT NULL,
      quantity REAL NOT NULL,
      rate REAL NOT NULL,
      amount REAL NOT NULL,
      FOREIGN KEY (invoice_id) REFERENCES invoices(id) ON DELETE CASCADE
    );
    CREATE TABLE IF NOT EXISTS business_info (
      id INTEGER PRIMARY KEY CHECK(id = 1),
      name TEXT NOT NULL,
      address TEXT,
      email TEXT,
      phone TEXT
    );",
    )?;

    add_column(db, "business_info", "logo TEXT")?;
    for c in ["smtp_host", "smtp_port", "smtp_secure", "smtp_user", "smtp_password", "smtp_from"] {
        add_column(db, "business_info", &format!("{c} TEXT"))?;
    }
    for c in [
        "tax_enabled INTEGER DEFAULT 0",
        "tax_rate REAL DEFAULT 0",
        // The original writes "VAT" in double quotes; kept exactly so the stored default matches
        "tax_name TEXT DEFAULT \"VAT\"",
        "currency TEXT DEFAULT 'ZAR'",
        "payment_details TEXT",
        "invoice_prefix TEXT DEFAULT 'INV-'",
        "invoice_next_number INTEGER DEFAULT 1",
        "quote_prefix TEXT DEFAULT 'QUO-'",
        "quote_next_number INTEGER DEFAULT 1",
        "credit_prefix TEXT DEFAULT 'CN-'",
        "credit_next_number INTEGER DEFAULT 1",
        "background TEXT",
        "payment_terms_days INTEGER DEFAULT 30",
        "date_format TEXT DEFAULT 'YYYY/MM/DD'",
        "quote_valid_days INTEGER DEFAULT 30",
        "default_invoice_notes TEXT",
        "default_quote_notes TEXT",
        "email_templates TEXT",
        "reminders_enabled INTEGER DEFAULT 0",
        "reminder_interval_days INTEGER DEFAULT 7",
        "reminder_max INTEGER DEFAULT 3",
        "quote_pictures INTEGER DEFAULT 0",
        "invoice_pictures INTEGER DEFAULT 0",
    ] {
        add_column(db, "business_info", c)?;
    }

    let has_business = db.query_row("SELECT 1 FROM business_info WHERE id = 1", [], |_| Ok(())).optional()?.is_some();
    if !has_business {
        db.execute(
            "INSERT INTO business_info (id, name, address, email, phone, logo) VALUES (1, ?1, ?2, ?3, ?4, NULL)",
            ["Your Business Name", "123 Business Street, City, Country", "contact@yourbusiness.com", "(555) 555-5555"],
        )?;
    }

    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS services (
      id TEXT PRIMARY KEY,
      name TEXT NOT NULL,
      description TEXT,
      rate REAL NOT NULL,
      currency TEXT DEFAULT 'ZAR',
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    );
    CREATE TABLE IF NOT EXISTS payments (
      id TEXT PRIMARY KEY,
      invoice_id TEXT NOT NULL,
      client_id TEXT NOT NULL,
      amount REAL NOT NULL,
      payment_date TEXT NOT NULL,
      payment_method TEXT DEFAULT 'bank_transfer',
      reference TEXT,
      notes TEXT,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      FOREIGN KEY (invoice_id) REFERENCES invoices(id) ON DELETE CASCADE,
      FOREIGN KEY (client_id) REFERENCES clients(id) ON DELETE CASCADE
    );
    CREATE TABLE IF NOT EXISTS recurring_invoices (
      id TEXT PRIMARY KEY,
      client_id TEXT NOT NULL,
      frequency TEXT NOT NULL CHECK(frequency IN ('daily', 'weekly', 'monthly', 'quarterly', 'yearly')),
      interval_count INTEGER DEFAULT 1,
      start_date TEXT NOT NULL,
      end_date TEXT,
      next_invoice_date TEXT NOT NULL,
      last_generated_date TEXT,
      due_days INTEGER DEFAULT 30,
      is_active INTEGER DEFAULT 1,
      auto_send INTEGER DEFAULT 0,
      subtotal REAL NOT NULL,
      tax REAL DEFAULT 0,
      total REAL NOT NULL,
      currency TEXT DEFAULT 'ZAR',
      notes TEXT,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      FOREIGN KEY (client_id) REFERENCES clients(id) ON DELETE CASCADE
    );
    CREATE TABLE IF NOT EXISTS recurring_invoice_items (
      id TEXT PRIMARY KEY,
      recurring_invoice_id TEXT NOT NULL,
      description TEXT NOT NULL,
      quantity REAL NOT NULL,
      rate REAL NOT NULL,
      amount REAL NOT NULL,
      FOREIGN KEY (recurring_invoice_id) REFERENCES recurring_invoices(id) ON DELETE CASCADE
    );
    CREATE TABLE IF NOT EXISTS quotes (
      id TEXT PRIMARY KEY,
      client_id TEXT NOT NULL,
      quote_number TEXT NOT NULL UNIQUE,
      date TEXT NOT NULL,
      valid_until TEXT NOT NULL,
      status TEXT DEFAULT 'draft' CHECK(status IN ('draft', 'sent', 'accepted', 'declined', 'expired', 'converted')),
      subtotal REAL NOT NULL,
      tax REAL DEFAULT 0,
      total REAL NOT NULL,
      currency TEXT DEFAULT 'ZAR',
      notes TEXT,
      converted_invoice_id TEXT,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      FOREIGN KEY (client_id) REFERENCES clients(id) ON DELETE CASCADE
    );
    CREATE TABLE IF NOT EXISTS quote_items (
      id TEXT PRIMARY KEY,
      quote_id TEXT NOT NULL,
      description TEXT NOT NULL,
      quantity REAL NOT NULL,
      rate REAL NOT NULL,
      amount REAL NOT NULL,
      FOREIGN KEY (quote_id) REFERENCES quotes(id) ON DELETE CASCADE
    );
    CREATE TABLE IF NOT EXISTS users (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      username TEXT NOT NULL UNIQUE,
      password_hash TEXT NOT NULL,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    );",
    )?;

    add_column(db, "users", "theme TEXT DEFAULT 'dark'")?;
    add_column(db, "invoices", "recurring_invoice_id TEXT")?;
    for c in ["last_reminder_at TEXT", "reminder_count INTEGER DEFAULT 0", "emailed_at TEXT"] {
        add_column(db, "invoices", c)?;
    }
    add_column(db, "clients", "archived INTEGER DEFAULT 0")?;
    for t in ["invoice_items", "quote_items", "recurring_invoice_items"] {
        add_column(db, t, "service_id TEXT")?;
    }
    for t in ["invoices", "quotes", "recurring_invoices"] {
        add_column(db, t, "site TEXT")?;
    }
    add_column(db, "services", "unit TEXT")?;
    for c in ["cost REAL", "image TEXT"] {
        add_column(db, "services", c)?;
    }
    add_column(db, "quotes", "deposit_invoice_id TEXT")?;

    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS credit_notes (
      id TEXT PRIMARY KEY,
      client_id TEXT NOT NULL,
      invoice_id TEXT NOT NULL,
      credit_number TEXT NOT NULL UNIQUE,
      date TEXT NOT NULL,
      reason TEXT,
      subtotal REAL NOT NULL,
      tax REAL DEFAULT 0,
      total REAL NOT NULL,
      currency TEXT DEFAULT 'ZAR',
      emailed_at TEXT,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      FOREIGN KEY (client_id) REFERENCES clients(id) ON DELETE CASCADE,
      FOREIGN KEY (invoice_id) REFERENCES invoices(id) ON DELETE CASCADE
    );
    CREATE TABLE IF NOT EXISTS credit_note_items (
      id TEXT PRIMARY KEY,
      credit_note_id TEXT NOT NULL,
      description TEXT NOT NULL,
      quantity REAL NOT NULL,
      rate REAL NOT NULL,
      amount REAL NOT NULL,
      service_id TEXT,
      FOREIGN KEY (credit_note_id) REFERENCES credit_notes(id) ON DELETE CASCADE
    );",
    )?;

    // Per-line tax and discount lines
    for t in ITEM_TABLES {
        for c in ["taxable INTEGER DEFAULT 1", "is_discount INTEGER DEFAULT 0", "discount_percent REAL", "unit TEXT", "cost REAL"] {
            add_column(db, t, c)?;
        }
    }
    Ok(())
}
