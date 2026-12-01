//! First launch: bring the data across from the original Invoicing App. Its folder holds
//! `data\invoicing.db` and `uploads\` (installed exe) or `public\uploads\` (run from source).
//! The old app's files are only read, never changed.

use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use crate::db::Database;
use crate::paths::DataDir;
use crate::store::{Result, refused};

/// An original Invoicing App's data, found in a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldApp {
    pub database: PathBuf,
    /// Its uploads folder, if it has one.
    pub uploads: Option<PathBuf>,
}

/// Looks for the original app's data in `folder`. The folder can be the app's folder (with
/// `data\` in it), its `data` folder, or the `invoicing.db` file itself.
pub fn find_old_app(folder: &Path) -> Option<OldApp> {
    let (database, app_root) = if folder.is_file() {
        let root = folder.parent().and_then(Path::parent).map(Path::to_path_buf);
        (folder.to_path_buf(), root)
    } else if folder.join("invoicing.db").is_file() {
        (folder.join("invoicing.db"), folder.parent().map(Path::to_path_buf))
    } else if folder.join("data").join("invoicing.db").is_file() {
        (folder.join("data").join("invoicing.db"), Some(folder.to_path_buf()))
    } else {
        return None;
    };
    let uploads = app_root.and_then(|root| [root.join("uploads"), root.join("public").join("uploads")].into_iter().find(|p| p.is_dir()));
    Some(OldApp { database, uploads })
}

/// What was brought across.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Imported {
    pub clients: i64,
    pub invoices: i64,
    pub quotes: i64,
    pub files: usize,
}

/// Imports the old app's data into a new, encrypted DN Invoicing database with this login.
/// Refused if DN Invoicing already has data. Returns the database, the recovery key (to show
/// once) and what was imported.
pub fn import(old: &OldApp, dir: &DataDir, username: &str, password: &str) -> Result<(Database, Zeroizing<String>, Imported)> {
    import_with_kdf(old, dir, username, password, crate::db::Kdf::DEFAULT)
}

#[doc(hidden)]
pub fn import_with_kdf(old: &OldApp, dir: &DataDir, username: &str, password: &str, kdf: crate::db::Kdf) -> Result<(Database, Zeroizing<String>, Imported)> {
    if Database::exists(&dir.database()) {
        return refused("DN Invoicing already has data, so nothing was imported");
    }
    let (db, recovery) = Database::import_plain_with_kdf(&old.database, &dir.database(), username, password, kdf)?;
    let mut files = 0;
    if let Some(from) = &old.uploads {
        std::fs::create_dir_all(dir.uploads())?;
        for entry in std::fs::read_dir(from)?.filter_map(|e| e.ok()) {
            let to = dir.uploads().join(entry.file_name());
            if entry.file_type().map(|t| t.is_file()).unwrap_or(false) && !to.exists() {
                std::fs::copy(entry.path(), &to)?;
                files += 1;
            }
        }
    }
    let count = |t: &str| -> Result<i64> { Ok(db.conn().query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))?) };
    let imported = Imported { clients: count("clients")?, invoices: count("invoices")?, quotes: count("quotes")?, files };
    Ok((db, recovery, imported))
}
