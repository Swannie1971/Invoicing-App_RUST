//! Recurring invoices: which schedules are due, and the next date after one runs.
//! Reference: `src/services/RecurringInvoiceScheduler.js`.

use chrono::NaiveDate;

use crate::dates::{add_days, add_months_js, add_years_js};
use crate::invoices::InvoiceStatus;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frequency {
    Daily,
    Weekly,
    Monthly,
    Quarterly,
    Yearly,
}

impl Frequency {
    pub const ALL: [Frequency; 5] = [Self::Daily, Self::Weekly, Self::Monthly, Self::Quarterly, Self::Yearly];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
            Self::Quarterly => "quarterly",
            Self::Yearly => "yearly",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_str() == s)
    }
}

/// Whether a schedule makes an invoice today: active, its next date has come, and it hasn't
/// ended. Dates compare as `YYYY-MM-DD` text, like the reference's SQL.
pub fn is_due(active: bool, next_invoice_date: &str, end_date: Option<&str>, today: &str) -> bool {
    active && next_invoice_date <= today && end_date.is_none_or(|end| end >= today)
}

/// The schedule's next date: one step on from its *scheduled* date (not from today), so a
/// schedule that was missed catches up one invoice per run. Unknown frequencies (None) keep
/// the date as it is, like the reference. Months and years overflow the JavaScript way
/// (Jan 31 + 1 month = Mar 3).
pub fn next_date(scheduled: NaiveDate, frequency: Option<Frequency>, interval: i64) -> NaiveDate {
    match frequency {
        Some(Frequency::Daily) => add_days(scheduled, interval),
        Some(Frequency::Weekly) => add_days(scheduled, 7 * interval),
        Some(Frequency::Monthly) => add_months_js(scheduled, interval),
        Some(Frequency::Quarterly) => add_months_js(scheduled, 3 * interval),
        Some(Frequency::Yearly) => add_years_js(scheduled, interval),
        None => scheduled,
    }
}

/// The status of an invoice the schedule makes: Sent if the schedule auto-sends, else Draft.
pub fn new_invoice_status(auto_send: bool) -> InvoiceStatus {
    if auto_send { InvoiceStatus::Sent } else { InvoiceStatus::Draft }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn due_schedules() {
        assert!(is_due(true, "2026-11-30", None, "2026-11-30"));
        assert!(is_due(true, "2026-11-01", Some("2026-11-30"), "2026-11-30"));
        assert!(!is_due(true, "2026-11-01", Some("2026-11-29"), "2026-11-30"));
        assert!(!is_due(true, "2026-12-01", None, "2026-11-30"));
        assert!(!is_due(false, "2026-11-01", None, "2026-11-30"));
    }

    #[test]
    fn next_dates() {
        let start = d(2026, 1, 31);
        assert_eq!(next_date(start, Some(Frequency::Daily), 3), d(2026, 2, 3));
        assert_eq!(next_date(start, Some(Frequency::Weekly), 2), d(2026, 2, 14));
        assert_eq!(next_date(start, Some(Frequency::Monthly), 1), d(2026, 3, 3));
        assert_eq!(next_date(start, Some(Frequency::Quarterly), 1), d(2026, 5, 1));
        assert_eq!(next_date(d(2028, 2, 29), Some(Frequency::Yearly), 1), d(2029, 3, 1));
        assert_eq!(next_date(start, None, 1), start);
        assert_eq!(Frequency::parse("monthly"), Some(Frequency::Monthly));
        assert_eq!(new_invoice_status(true), InvoiceStatus::Sent);
    }
}
