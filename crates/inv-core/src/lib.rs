//! DN Invoicing's rules: line totals, tax, discounts, balances, numbering, deposits, credit
//! notes and dates. Pure logic with no I/O, so it can be unit-tested against the reference app.
//! (Filled in during phase 1.)

/// The app's display name, used in window titles and messages.
pub const APP_NAME: &str = "DN Invoicing";

#[cfg(test)]
mod tests {
    #[test]
    fn app_name() {
        assert_eq!(super::APP_NAME, "DN Invoicing");
    }
}
