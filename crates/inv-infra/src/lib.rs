//! Everything that touches the outside world: SQLite, PDFs, email, files, backups and
//! self-update.

pub mod backups;
pub mod db;
pub mod documents;
pub mod email;
pub mod import;
pub mod mail;
pub mod paths;
pub mod pdf;
pub mod reports;
pub mod self_update;
pub mod store;
pub mod uploads;
