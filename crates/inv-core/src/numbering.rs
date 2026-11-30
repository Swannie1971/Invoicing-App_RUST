//! Sequential document numbers (INV-0001, QUO-0001, CN-0001, ...), set up under Business Info.
//! Every invoice (typed in, converted from a quote or made by a recurring schedule) takes its
//! number from here, so numbers never repeat. Numbers already used are skipped, never reused.
//! Reference: `src/numbering.js`. The database side (reading the counter, checking which
//! numbers exist, saving the counter) lives in inv-infra; the decisions are here.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocKind {
    Invoice,
    Quote,
    CreditNote,
}

impl DocKind {
    pub fn label(self) -> &'static str {
        match self {
            DocKind::Invoice => "Invoice",
            DocKind::Quote => "Quote",
            DocKind::CreditNote => "Credit note",
        }
    }

    pub fn default_prefix(self) -> &'static str {
        match self {
            DocKind::Invoice => "INV-",
            DocKind::Quote => "QUO-",
            DocKind::CreditNote => "CN-",
        }
    }
}

/// `INV-` + 7 -> `INV-0007` (at least 4 digits).
pub fn format_number(prefix: &str, number: i64) -> String {
    format!("{prefix}{number:04}")
}

/// The counter as stored: anything below 1 or unreadable counts as 1.
pub fn clean_next(next: Option<f64>) -> i64 {
    match next {
        Some(n) if n.is_finite() && n >= 1.0 => n.floor() as i64,
        _ => 1,
    }
}

/// The next free number from `next` on, skipping numbers already taken (e.g. typed in by
/// hand). Returns the number and its sequence; the counter should then be set to sequence + 1.
pub fn next_free(prefix: &str, next: i64, exists: impl Fn(&str) -> bool) -> (String, i64) {
    let mut n = next.max(1);
    while exists(&format_number(prefix, n)) {
        n += 1;
    }
    (format_number(prefix, n), n)
}

/// What to do with the number on a new document's form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NumberChoice {
    /// Blank, or the suggested next number: take the next number in the sequence.
    Allocate,
    /// Anything else is used as typed.
    Typed(String),
}

/// `resolveNumber`: blank or the suggested number allocates the next one; anything else is
/// used as typed if it isn't taken. `suggested` is the current `next_free` number.
pub fn resolve_number(
    kind: DocKind,
    requested: &str,
    suggested: &str,
    exists: impl Fn(&str) -> bool,
) -> Result<NumberChoice, String> {
    let wanted = requested.trim();
    if wanted.is_empty() || wanted == suggested {
        return Ok(NumberChoice::Allocate);
    }
    if exists(wanted) {
        return Err(format!("{} number {wanted} is already used", kind.label()));
    }
    Ok(NumberChoice::Typed(wanted.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_with_four_digits() {
        assert_eq!(format_number("INV-", 7), "INV-0007");
        assert_eq!(format_number("QUO-", 12345), "QUO-12345");
        assert_eq!(format_number("", 1), "0001");
    }

    #[test]
    fn skips_used_numbers() {
        let used = ["INV-0003", "INV-0004"];
        let exists = |n: &str| used.contains(&n);
        assert_eq!(next_free("INV-", 3, exists), ("INV-0005".to_string(), 5));
        assert_eq!(next_free("INV-", 0, exists), ("INV-0001".to_string(), 1));
        assert_eq!(clean_next(None), 1);
        assert_eq!(clean_next(Some(-4.0)), 1);
        assert_eq!(clean_next(Some(12.0)), 12);
    }

    #[test]
    fn resolving_a_typed_number() {
        let used = ["CN-0001"];
        let exists = |n: &str| used.contains(&n);
        assert_eq!(resolve_number(DocKind::CreditNote, "  ", "CN-0002", exists), Ok(NumberChoice::Allocate));
        assert_eq!(resolve_number(DocKind::CreditNote, "CN-0002", "CN-0002", exists), Ok(NumberChoice::Allocate));
        assert_eq!(resolve_number(DocKind::CreditNote, " X-9 ", "CN-0002", exists), Ok(NumberChoice::Typed("X-9".into())));
        assert_eq!(
            resolve_number(DocKind::CreditNote, "CN-0001", "CN-0002", exists),
            Err("Credit note number CN-0001 is already used".into())
        );
    }
}
