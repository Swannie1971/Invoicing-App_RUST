//! Dates are stored as `YYYY-MM-DD` and always worked out in local time, never UTC, so they
//! don't shift by a day in timezones behind UTC (e.g. the US).
//! Reference: `src/utils/dates.js`, `src/overdue.js` (`today`), the recurring scheduler and
//! `paymentTermsDays` in `src/server.js`.

use chrono::{Datelike, Days, Local, NaiveDate, NaiveDateTime};

/// How dates are shown (Business Info > Date format).
pub const DATE_FORMATS: [&str; 4] = ["YYYY/MM/DD", "MM/DD/YYYY", "DD/MM/YYYY", "MMM D, YYYY"];
pub const DEFAULT_DATE_FORMAT: &str = "YYYY/MM/DD";

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// The saved format if it's one of the four, otherwise the default.
pub fn clean_date_format(format: Option<&str>) -> &'static str {
    format
        .and_then(|f| DATE_FORMATS.iter().find(|d| **d == f).copied())
        .unwrap_or(DEFAULT_DATE_FORMAT)
}

/// Today in local time.
pub fn today() -> NaiveDate {
    Local::now().date_naive()
}

/// A date as stored: `YYYY-MM-DD`.
pub fn iso(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

/// `parseISODate`: the date at the start of a stored value (`YYYY-MM-DD...`).
pub fn parse_iso(value: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(value.get(..10)?, "%Y-%m-%d").ok()
}

/// Year, month and day of a stored date (`YYYY-MM-DD`) or a timestamp. Timestamps with a
/// timezone (`...Z`, as `createdAt` is saved) are turned into the local date; ones without
/// (SQLite's `CURRENT_TIMESTAMP`, `YYYY-MM-DD HH:MM:SS`) are taken as local already.
pub fn date_of(value: &str) -> Option<NaiveDate> {
    let text = value.trim();
    if text.len() == 10 {
        return NaiveDate::parse_from_str(text, "%Y-%m-%d").ok();
    }
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(text) {
        return Some(t.with_timezone(&Local).date_naive());
    }
    for f in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S%.f"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(text, f) {
            return Some(t.date());
        }
    }
    None
}

/// `formatDateAs`: a date in one of the four formats. Unknown formats use `YYYY/MM/DD`.
pub fn format_date(date: NaiveDate, format: &str) -> String {
    let (y, m, d) = (date.year(), date.month(), date.day());
    match format {
        "MM/DD/YYYY" => format!("{m:02}/{d:02}/{y}"),
        "DD/MM/YYYY" => format!("{d:02}/{m:02}/{y}"),
        "MMM D, YYYY" => format!("{} {d}, {y}", MONTHS[m as usize - 1]),
        _ => format!("{y}/{m:02}/{d:02}"),
    }
}

/// `formatDateAs` for a stored value; empty if it isn't a date.
pub fn format_stored(value: &str, format: &str) -> String {
    date_of(value).map(|d| format_date(d, format)).unwrap_or_default()
}

pub fn add_days(date: NaiveDate, days: i64) -> NaiveDate {
    if days >= 0 {
        date.checked_add_days(Days::new(days as u64)).unwrap_or(date)
    } else {
        date.checked_sub_days(Days::new(days.unsigned_abs())).unwrap_or(date)
    }
}

/// JavaScript `setMonth(getMonth() + n)`: the same day number in the month n months on, and
/// if that month is shorter, the extra days run into the next month (Jan 31 + 1 month =
/// Mar 3, or Mar 2 in a leap year).
pub fn add_months_js(date: NaiveDate, months: i64) -> NaiveDate {
    let index = date.year() as i64 * 12 + date.month0() as i64 + months;
    let (year, month0) = (index.div_euclid(12) as i32, index.rem_euclid(12) as u32);
    match NaiveDate::from_ymd_opt(year, month0 + 1, 1) {
        Some(first) => add_days(first, date.day() as i64 - 1),
        None => date,
    }
}

/// JavaScript `setFullYear(getFullYear() + n)`: Feb 29 in a non-leap year becomes Mar 1.
pub fn add_years_js(date: NaiveDate, years: i64) -> NaiveDate {
    add_months_js(date, years * 12)
}

/// `paymentTermsDays`: the saved number of days if it's a whole number of 0 or more, else 30.
pub fn payment_terms_days(saved: Option<f64>) -> i64 {
    match saved {
        Some(d) if d.is_finite() && d >= 0.0 && d.fract() == 0.0 => d as i64,
        _ => 30,
    }
}

/// The due date for a document dated `date` with these payment terms.
pub fn due_date(date: NaiveDate, terms_days: i64) -> NaiveDate {
    add_days(date, terms_days)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn the_four_formats() {
        let date = d(2026, 3, 7);
        assert_eq!(format_date(date, "YYYY/MM/DD"), "2026/03/07");
        assert_eq!(format_date(date, "MM/DD/YYYY"), "03/07/2026");
        assert_eq!(format_date(date, "DD/MM/YYYY"), "07/03/2026");
        assert_eq!(format_date(date, "MMM D, YYYY"), "Mar 7, 2026");
        assert_eq!(format_date(date, "nonsense"), "2026/03/07");
        assert_eq!(clean_date_format(Some("MM/DD/YYYY")), "MM/DD/YYYY");
        assert_eq!(clean_date_format(Some("x")), "YYYY/MM/DD");
        assert_eq!(clean_date_format(None), "YYYY/MM/DD");
    }

    #[test]
    fn stored_values() {
        assert_eq!(format_stored("2026-12-01", "MMM D, YYYY"), "Dec 1, 2026");
        assert_eq!(format_stored("2026-12-01 23:30:00", "YYYY/MM/DD"), "2026/12/01");
        assert_eq!(format_stored("", "YYYY/MM/DD"), "");
        assert_eq!(format_stored("not a date", "YYYY/MM/DD"), "");
        assert_eq!(parse_iso("2026-02-03T10:00:00.000Z"), Some(d(2026, 2, 3)));
        assert_eq!(iso(d(2026, 2, 3)), "2026-02-03");
        // A UTC timestamp becomes the local date (whatever timezone the tests run in).
        let utc = "2026-06-15T12:00:00.000Z";
        let expected = chrono::DateTime::parse_from_rfc3339(utc).unwrap().with_timezone(&Local).date_naive();
        assert_eq!(date_of(utc), Some(expected));
    }

    #[test]
    fn months_overflow_like_javascript() {
        // Checked with Bun: new Date(y, m, d).setMonth(...)
        assert_eq!(add_months_js(d(2026, 1, 31), 1), d(2026, 3, 3));
        assert_eq!(add_months_js(d(2028, 1, 31), 1), d(2028, 3, 2));
        assert_eq!(add_months_js(d(2026, 1, 15), 1), d(2026, 2, 15));
        assert_eq!(add_months_js(d(2026, 11, 30), 3), d(2027, 3, 2));
        assert_eq!(add_months_js(d(2026, 12, 5), 1), d(2027, 1, 5));
        assert_eq!(add_years_js(d(2028, 2, 29), 1), d(2029, 3, 1));
        assert_eq!(add_years_js(d(2026, 5, 1), 2), d(2028, 5, 1));
    }

    #[test]
    fn terms_and_due_dates() {
        assert_eq!(payment_terms_days(Some(14.0)), 14);
        assert_eq!(payment_terms_days(Some(0.0)), 0);
        assert_eq!(payment_terms_days(Some(-1.0)), 30);
        assert_eq!(payment_terms_days(Some(7.5)), 30);
        assert_eq!(payment_terms_days(None), 30);
        assert_eq!(due_date(d(2026, 12, 20), 30), d(2027, 1, 19));
    }
}
