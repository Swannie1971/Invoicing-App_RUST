//! Everything that touches the outside world: SQLite, PDFs, email, files, backups and
//! self-update.

pub mod backups;
pub mod db;
pub mod import;
pub mod paths;
pub mod pdf;
pub mod store;
pub mod uploads;
