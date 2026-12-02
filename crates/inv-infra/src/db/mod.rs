//! The database: SQLite in the original Invoicing App's format (see `schema`), kept encrypted
//! on disk (see `vault`). While unlocked it lives in memory; `save` writes it back encrypted.

pub mod schema;
pub mod vault;

use std::path::Path;

use rusqlite::{Connection, MAIN_DB, OpenFlags};
use zeroize::Zeroizing;

pub use vault::{Kdf, VaultError};
use vault::Vault;

#[derive(Debug)]
pub enum DbError {
    Vault(VaultError),
    Sql(rusqlite::Error),
}

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DbError::Vault(e) => write!(f, "{e}"),
            DbError::Sql(e) => write!(f, "Database error: {e}"),
        }
    }
}

impl std::error::Error for DbError {}

impl From<VaultError> for DbError {
    fn from(e: VaultError) -> Self {
        DbError::Vault(e)
    }
}

impl From<rusqlite::Error> for DbError {
    fn from(e: rusqlite::Error) -> Self {
        DbError::Sql(e)
    }
}

/// An unlocked database.
pub struct Database {
    conn: Connection,
    vault: Vault,
}

/// Shows only who it's unlocked for (never keys or data).
impl std::fmt::Debug for Database {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Database").field("username", &self.username()).finish_non_exhaustive()
    }
}

/// An in-memory database holding `bytes` (a whole SQLite file), brought up to date.
fn load(bytes: &[u8]) -> Result<Connection, DbError> {
    let mut conn = Connection::open_in_memory()?;
    if !bytes.is_empty() {
        conn.deserialize_read_exact(MAIN_DB, bytes, bytes.len(), false)?;
    }
    conn.execute_batch("PRAGMA foreign_keys = ON")?;
    schema::setup(&conn)?;
    Ok(conn)
}

impl Database {
    /// A new, empty database at `path` with its first login. Returns the recovery key, to
    /// show once.
    pub fn create(path: &Path, username: &str, password: &str) -> Result<(Database, Zeroizing<String>), DbError> {
        Self::create_with_kdf(path, username, password, Kdf::DEFAULT)
    }

    #[doc(hidden)]
    pub fn create_with_kdf(path: &Path, username: &str, password: &str, kdf: Kdf) -> Result<(Database, Zeroizing<String>), DbError> {
        Self::create_from(&[], path, username, password, kdf)
    }

    /// A new encrypted database at `path` holding a copy of the original app's (plain)
    /// `invoicing.db`. The original is opened read-only and never changed.
    pub fn import_plain(original: &Path, path: &Path, username: &str, password: &str) -> Result<(Database, Zeroizing<String>), DbError> {
        Self::import_plain_with_kdf(original, path, username, password, Kdf::DEFAULT)
    }

    #[doc(hidden)]
    pub fn import_plain_with_kdf(original: &Path, path: &Path, username: &str, password: &str, kdf: Kdf) -> Result<(Database, Zeroizing<String>), DbError> {
        let mut source = Connection::open_with_flags(original, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        let bytes = Zeroizing::new(source.serialize(MAIN_DB)?.to_vec());
        drop(source);
        Self::create_from(&bytes, path, username, password, kdf)
    }

    fn create_from(bytes: &[u8], path: &Path, username: &str, password: &str, kdf: Kdf) -> Result<(Database, Zeroizing<String>), DbError> {
        let (vault, recovery) = Vault::create(path, username, password, kdf)?;
        let mut db = Database { conn: load(bytes)?, vault };
        db.save()?;
        Ok((db, recovery))
    }

    /// Opens the database at `path` with a login.
    pub fn unlock(path: &Path, username: &str, password: &str) -> Result<Database, DbError> {
        let (vault, bytes) = Vault::unlock(path, username, password)?;
        Ok(Database { conn: load(&bytes)?, vault })
    }

    /// Opens the database with the recovery key. Set a new password with `set_login` next.
    pub fn unlock_with_recovery_key(path: &Path, key: &str) -> Result<Database, DbError> {
        let (vault, bytes) = Vault::unlock_with_recovery_key(path, key)?;
        Ok(Database { conn: load(&bytes)?, vault })
    }

    /// Whether there's an encrypted database at `path` (the first launch has none).
    pub fn exists(path: &Path) -> bool {
        vault::is_vault(path)
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn username(&self) -> Option<&str> {
        self.vault.username()
    }

    /// Makes a change: runs `change` in a transaction, and if it succeeds, commits and saves
    /// the database to disk. If it fails (or saving fails) nothing is kept.
    pub fn write<T, E>(&mut self, change: impl FnOnce(&rusqlite::Transaction) -> Result<T, E>) -> Result<T, E>
    where
        E: From<DbError>,
    {
        let tx = self.conn.transaction().map_err(|e| E::from(DbError::Sql(e)))?;
        let value = change(&tx)?;
        tx.commit().map_err(|e| E::from(DbError::Sql(e)))?;
        self.save().map_err(E::from)?;
        Ok(value)
    }

    /// Writes the database to disk, encrypted. (`write` does this after every change.)
    pub fn save(&mut self) -> Result<(), DbError> {
        let data = self.conn.serialize(MAIN_DB)?;
        self.vault.save(&data)?;
        Ok(())
    }

    /// Writes a backup to `path`: a copy of the database with `uploads` (file name and contents
    /// of the logo, background and product pictures) packed inside, encrypted with the current
    /// login and recovery key. The live database isn't changed.
    pub fn backup_to(&mut self, path: &Path, uploads: &[(String, Vec<u8>)]) -> Result<(), DbError> {
        let bytes = Zeroizing::new(self.conn.serialize(MAIN_DB)?.to_vec());
        let mut copy = Connection::open_in_memory()?;
        copy.deserialize_read_exact(MAIN_DB, &bytes[..], bytes.len(), false)?;
        copy.execute_batch("DROP TABLE IF EXISTS backup_uploads; CREATE TABLE backup_uploads (name TEXT PRIMARY KEY, data BLOB NOT NULL)")?;
        {
            let mut insert = copy.prepare("INSERT OR REPLACE INTO backup_uploads (name, data) VALUES (?1, ?2)")?;
            for (name, data) in uploads {
                insert.execute(rusqlite::params![name, data])?;
            }
        }
        let data = copy.serialize(MAIN_DB)?;
        self.vault.save_to(path, &data)?;
        Ok(())
    }

    /// Replaces this database's data with a backup's (opened with `Backup::open`). The login
    /// stays the current one. Returns the uploaded files packed in the backup, for the caller to
    /// put back. Saves.
    pub fn restore(&mut self, backup: Backup) -> Result<Vec<(String, Vec<u8>)>, DbError> {
        let conn = backup.conn;
        let has_uploads = conn.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'backup_uploads'", [], |_| Ok(())).is_ok();
        let mut uploads = Vec::new();
        if has_uploads {
            let mut stmt = conn.prepare("SELECT name, data FROM backup_uploads")?;
            uploads = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            drop(stmt);
            conn.execute_batch("DROP TABLE backup_uploads")?;
        }
        self.conn = conn;
        self.save()?;
        Ok(uploads)
    }

    /// True if `password` is the current login's password.
    pub fn check_password(&self, password: &str) -> bool {
        self.vault.check_password(password)
    }

    /// Changes the login (username and password) and saves.
    pub fn set_login(&mut self, username: &str, password: &str) -> Result<(), DbError> {
        self.vault.set_login(username, password)?;
        self.save()
    }

    /// Makes a new recovery key (the old one stops working) and saves. Returns it, to show once.
    pub fn replace_recovery_key(&mut self) -> Result<Zeroizing<String>, DbError> {
        let key = self.vault.replace_recovery_key()?;
        self.save()?;
        Ok(key)
    }
}

/// A backup file, unlocked and ready to restore (`Database::restore`).
pub struct Backup {
    conn: Connection,
}

impl Backup {
    /// Opens a backup with the login that was in use when it was made.
    pub fn open(path: &Path, username: &str, password: &str) -> Result<Backup, DbError> {
        let (_, bytes) = Vault::unlock(path, username, password)?;
        Ok(Backup { conn: load(&bytes)? })
    }

    /// Opens a backup with the recovery key that was in use when it was made.
    pub fn open_with_recovery_key(path: &Path, key: &str) -> Result<Backup, DbError> {
        let (_, bytes) = Vault::unlock_with_recovery_key(path, key)?;
        Ok(Backup { conn: load(&bytes)? })
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }
}

/// Opens a plain (unencrypted) SQLite file and brings its tables up to date. Only used by
/// tests and tools; the app itself uses `Database`.
#[doc(hidden)]
pub fn open_plain(path: &Path) -> rusqlite::Result<Connection> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let db = Connection::open(path)?;
    db.execute_batch("PRAGMA foreign_keys = ON")?;
    schema::setup(&db)?;
    Ok(db)
}
