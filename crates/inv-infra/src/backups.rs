//! Backups: a complete copy of the data in one file, made daily (the newest 14 are kept) and on
//! request. Ported from the original's `src/backups.js`, with one change: backups are encrypted
//! like the database (they hold all the business's data), so a backup opens with the login or
//! recovery key that was in use when it was made. The uploaded pictures the data uses are packed
//! inside, as in the original.

use std::path::PathBuf;

use chrono::{DateTime, Local};

use crate::db::{Backup, Database};
use crate::paths::DataDir;
use crate::store::{Result, StoreError, refused};
use crate::uploads;

/// How many backups are kept.
pub const KEEP: usize = 14;
/// A new backup is due when the newest is this old.
pub const EVERY: chrono::Duration = chrono::Duration::hours(24);

#[derive(Clone, Debug, PartialEq)]
pub struct BackupInfo {
    /// e.g. `invoicing-2026-11-30_09-15-00.dninv`
    pub name: String,
    pub size: u64,
    /// When it was made (local time, from its name).
    pub made: chrono::NaiveDateTime,
}

const PREFIX: &str = "invoicing-";
const SUFFIX: &str = ".dninv";
const STAMP: &str = "%Y-%m-%d_%H-%M-%S";

fn parse_name(name: &str) -> Option<chrono::NaiveDateTime> {
    let stamp = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    chrono::NaiveDateTime::parse_from_str(stamp, STAMP).ok()
}

/// The backups in the folder, newest first.
pub fn list(dir: &DataDir) -> Vec<BackupInfo> {
    let Ok(entries) = std::fs::read_dir(dir.backups()) else { return Vec::new() };
    let mut out: Vec<BackupInfo> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let made = parse_name(&name)?;
            Some(BackupInfo { size: e.metadata().ok()?.len(), name, made })
        })
        .collect();
    out.sort_by(|a, b| b.made.cmp(&a.made));
    out
}

/// The full path of a backup, if `name` is one of ours and exists (no path tricks).
pub fn path_of(dir: &DataDir, name: &str) -> Option<PathBuf> {
    parse_name(name)?;
    let file = dir.backups().join(name);
    file.exists().then_some(file)
}

/// Makes a backup now. Old backups beyond the newest 14 are removed.
pub fn create(dir: &DataDir, db: &mut Database, now: DateTime<Local>) -> Result<BackupInfo> {
    std::fs::create_dir_all(dir.backups())?;
    // Two backups in the same second get distinct names
    let mut when = now.naive_local();
    let mut name = format!("{PREFIX}{}{SUFFIX}", when.format(STAMP));
    while dir.backups().join(&name).exists() {
        when += chrono::Duration::seconds(1);
        name = format!("{PREFIX}{}{SUFFIX}", when.format(STAMP));
    }
    let files = uploads::used(dir, db.conn())?;
    db.backup_to(&dir.backups().join(&name), &files)?;

    for old in list(dir).into_iter().skip(KEEP) {
        let _ = std::fs::remove_file(dir.backups().join(&old.name));
    }
    list(dir).into_iter().find(|b| b.name == name).ok_or(StoreError::NotFound("Backup"))
}

/// Makes a backup if the newest is a day old or there's none. Returns it if one was made.
pub fn backup_if_due(dir: &DataDir, db: &mut Database, now: DateTime<Local>) -> Result<Option<BackupInfo>> {
    let due = match list(dir).first() {
        None => true,
        Some(newest) => now.naive_local() - newest.made >= EVERY,
    };
    if due { create(dir, db, now).map(Some) } else { Ok(None) }
}

/// How to unlock the backup being restored.
pub enum Unlock<'a> {
    Login { username: &'a str, password: &'a str },
    RecoveryKey(&'a str),
}

/// What a restore did.
#[derive(Clone, Debug, PartialEq)]
pub struct Restored {
    /// The backup of the data as it was just before, so the restore can be undone.
    pub safety_backup: String,
    /// Uploaded pictures put back from the backup (ones already there are left alone).
    pub files_restored: usize,
}

/// Restores a backup: the current data is backed up first, then replaced by the backup's.
/// The login stays the current one.
pub fn restore(dir: &DataDir, db: &mut Database, name: &str, unlock: Unlock, now: DateTime<Local>) -> Result<Restored> {
    let Some(file) = path_of(dir, name) else { return Err(StoreError::NotFound("Backup")) };
    // Opened before the safety backup, which may remove the oldest backup (maybe this one)
    let backup = match unlock {
        Unlock::Login { username, password } => Backup::open(&file, username, password),
        Unlock::RecoveryKey(key) => Backup::open_with_recovery_key(&file, key),
    };
    let backup = match backup {
        Ok(b) => b,
        Err(crate::db::DbError::Vault(crate::db::VaultError::WrongLogin)) => {
            return refused("That login doesn't open this backup. Use the login (or recovery key) from when it was made.");
        }
        Err(crate::db::DbError::Vault(crate::db::VaultError::Damaged(_))) => return refused("That file is not a DN Invoicing backup"),
        Err(e) => return Err(e.into()),
    };
    let safety = create(dir, db, now)?;
    let files = db.restore(backup)?;
    let files_restored = uploads::put_back(dir, &files)?;
    Ok(Restored { safety_backup: safety.name, files_restored })
}
