//! DN Invoicing's rules: line totals, tax, discounts, balances, numbering, deposits, credit
//! notes and dates. Pure logic with no database or files, unit-tested against the behaviour of
//! the original Invoicing App (Bun), which these modules port.

pub mod app_update;
pub mod credit;
pub mod csv;
pub mod dates;
pub mod email;
pub mod help;
pub mod invoices;
pub mod lines;
pub mod money;
pub mod numbering;
pub mod quotes;
pub mod recurring;

/// The app's display name, used in window titles and messages.
pub const APP_NAME: &str = "DN Invoicing";
