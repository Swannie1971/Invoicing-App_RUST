//! Money rounding and display, matching JavaScript exactly.
//!
//! The reference app rounds with `Math.round(x * 100) / 100` and shows money with
//! `toFixed(2)`. Both differ from Rust's built-ins on halves (`Math.round` rounds halves
//! towards +infinity, `toFixed` rounds exact ties away from zero), so they are ported here
//! instead of using `f64::round` or `format!("{:.2}")` directly.
//! Reference: `src/lineItems.js`, `src/server.js` (`roundCents`), `src/utils/currency.js`.

/// JavaScript `Math.round`: the nearest whole number, with halves going up (towards +infinity).
pub fn js_round(x: f64) -> f64 {
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// `Math.round((amount || 0) * 100) / 100`: rounds to whole cents. NaN counts as 0.
pub fn round_cents(amount: f64) -> f64 {
    if amount.is_nan() {
        return 0.0;
    }
    js_round(amount * 100.0) / 100.0
}

/// JavaScript `x.toFixed(2)`. Rust's `{:.2}` agrees except on exact ties (such as 0.125),
/// where JavaScript rounds away from zero and Rust rounds to even.
pub fn to_fixed_2(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    let a = x.abs();
    // An exact tie at the third decimal is a multiple of 1/16 (see the module tests), so it
    // has at most 4 exact decimals and a * 10000 is a whole number.
    if (a * 16.0).fract() == 0.0 && a < 1e15 {
        let tenths_of_cents = a * 10000.0;
        if tenths_of_cents % 100.0 == 50.0 {
            let cents = (tenths_of_cents + 50.0) / 100.0;
            let sign = if x < 0.0 { "-" } else { "" };
            return format!("{sign}{}.{:02}", (cents / 100.0).floor() as i64, (cents % 100.0) as i64);
        }
    }
    format!("{x:.2}")
}

/// `parseFloat(x.toFixed(2))`: what the forms do with a calculated tax before saving it.
pub fn fixed_2(x: f64) -> f64 {
    to_fixed_2(x).parse().unwrap_or(0.0)
}

/// Currencies the business can choose (Business Info): (code, symbol, name). The original had
/// only ZAR and USD (`CURRENCY_SYMBOLS`); DN Invoicing adds more. Symbols are ones the PDFs'
/// built-in fonts can print (WinAnsi), so e.g. the rupee is "Rs" and the naira "NGN".
/// Letter symbols end in a space where they'd otherwise run into the number.
pub const CURRENCIES: [(&str, &str, &str); 30] = [
    ("ZAR", "R", "South African Rand"),
    ("USD", "$", "US Dollar"),
    ("EUR", "\u{20AC}", "Euro"),
    ("GBP", "\u{A3}", "British Pound"),
    ("AUD", "A$", "Australian Dollar"),
    ("CAD", "C$", "Canadian Dollar"),
    ("NZD", "NZ$", "New Zealand Dollar"),
    ("CHF", "CHF ", "Swiss Franc"),
    ("SEK", "kr ", "Swedish Krona"),
    ("NOK", "kr ", "Norwegian Krone"),
    ("DKK", "kr ", "Danish Krone"),
    ("PLN", "PLN ", "Polish Zloty"),
    ("INR", "Rs ", "Indian Rupee"),
    ("CNY", "\u{A5}", "Chinese Yuan"),
    ("SGD", "S$", "Singapore Dollar"),
    ("HKD", "HK$", "Hong Kong Dollar"),
    ("MYR", "RM", "Malaysian Ringgit"),
    ("PHP", "PHP ", "Philippine Peso"),
    ("AED", "AED ", "UAE Dirham"),
    ("SAR", "SAR ", "Saudi Riyal"),
    ("ILS", "ILS ", "Israeli Shekel"),
    ("BRL", "R$", "Brazilian Real"),
    ("MXN", "MX$", "Mexican Peso"),
    ("NAD", "N$", "Namibian Dollar"),
    ("BWP", "P", "Botswana Pula"),
    ("ZMW", "K", "Zambian Kwacha"),
    ("KES", "KSh ", "Kenyan Shilling"),
    ("NGN", "NGN ", "Nigerian Naira"),
    ("GHS", "GHS ", "Ghanaian Cedi"),
    ("MUR", "Rs ", "Mauritian Rupee"),
];
pub const DEFAULT_CURRENCY: &str = "ZAR";

pub fn is_supported_currency(code: &str) -> bool {
    CURRENCIES.iter().any(|(c, _, _)| *c == code)
}

/// The symbol for a currency code; unknown codes get the default currency's symbol.
pub fn currency_symbol(code: &str) -> &'static str {
    CURRENCIES
        .iter()
        .find(|(c, _, _)| *c == code)
        .or_else(|| CURRENCIES.iter().find(|(c, _, _)| *c == DEFAULT_CURRENCY))
        .map(|(_, s, _)| *s)
        .unwrap_or("R")
}

/// Money for display: `R1234.50`, `$80.00`; negatives (discounts) show as `-R120.00`.
pub fn format_currency(amount: f64, currency: &str) -> String {
    let value = if amount.is_nan() { 0.0 } else { amount };
    let sign = if value < -0.004 { "-" } else { "" };
    format!("{sign}{}{}", currency_symbol(currency), to_fixed_2(value.abs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_round_halves_go_up() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(0.49999999999999994), 0.0);
        assert_eq!(js_round(-0.4), 0.0);
    }

    #[test]
    fn round_cents_matches_js() {
        // Values checked with Bun: Math.round(x * 100) / 100
        assert_eq!(round_cents(1.005), 1.0); // 1.005 * 100 = 100.49999999999999
        assert_eq!(round_cents(2.675), 2.68);
        assert_eq!(round_cents(49.995), 50.0); // 4999.5 rounds up
        assert_eq!(round_cents(-1.555), -1.55);
        assert_eq!(round_cents(-0.125), -0.12);
        assert_eq!(round_cents(f64::NAN), 0.0);
        assert_eq!(round_cents(0.1 + 0.2), 0.3);
    }

    #[test]
    fn to_fixed_matches_js() {
        // Values checked with Bun: x.toFixed(2)
        for (x, js) in [
            (0.125, "0.13"),
            (0.375, "0.38"),
            (-0.125, "-0.13"),
            (2.5, "2.50"),
            (1.005, "1.00"),
            (2.675, "2.67"),
            (49.995, "49.99"),
            (1.0 / 3.0, "0.33"),
            (1234.5678, "1234.57"),
            (-0.001, "-0.00"),
            (0.0, "0.00"),
            (1.125, "1.13"),
            (10.625, "10.63"),
        ] {
            assert_eq!(to_fixed_2(x), js, "toFixed({x})");
        }
    }

    #[test]
    fn currency_display() {
        assert_eq!(format_currency(1234.5, "ZAR"), "R1234.50");
        assert_eq!(format_currency(-120.0, "USD"), "-$120.00");
        assert_eq!(format_currency(-0.004, "USD"), "$0.00");
        assert_eq!(format_currency(5.0, "XYZ"), "R5.00");
        assert!(is_supported_currency("USD"));
        assert!(!is_supported_currency("XYZ"));
        assert_eq!(format_currency(5.0, "EUR"), "\u{20AC}5.00");
        assert_eq!(format_currency(-12.5, "GBP"), "-\u{A3}12.50");
        assert_eq!(format_currency(1000.0, "CHF"), "CHF 1000.00");
    }
}
