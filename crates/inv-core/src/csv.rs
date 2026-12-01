//! CSV that opens cleanly in Excel: UTF-8 with a BOM, CRLF line endings, amounts as plain
//! numbers. Text starting with = + - @ (or a tab / carriage return) gets a ' in front, so
//! spreadsheet programs don't run it as a formula. Reference: `toCsv` in `src/reports.js`.

use crate::money::to_fixed_2;

/// One cell's value.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    /// Text (None = empty).
    Text(Option<String>),
    /// An amount, written with 2 decimals (None = empty).
    Money(Option<f64>),
    /// A number written as it is (None = empty).
    Number(Option<f64>),
}

impl Cell {
    pub fn text(s: impl Into<String>) -> Cell {
        Cell::Text(Some(s.into()))
    }

    pub fn money(v: f64) -> Cell {
        Cell::Money(Some(v))
    }
}

fn text_cell(text: &str) -> String {
    let mut t = text.to_string();
    if t.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        t.insert(0, '\'');
    }
    if t.contains(['"', ',', '\r', '\n']) { format!("\"{}\"", t.replace('"', "\"\"")) } else { t }
}

/// A number as JavaScript's `String(n)` writes it.
pub fn js_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e21 { format!("{}", n as i64) } else { format!("{n}") }
}

fn cell(c: &Cell) -> String {
    match c {
        Cell::Text(None) | Cell::Money(None) | Cell::Number(None) => String::new(),
        Cell::Text(Some(t)) => text_cell(t),
        Cell::Money(Some(v)) => to_fixed_2(if v.is_finite() { *v } else { 0.0 }),
        Cell::Number(Some(v)) => js_number(*v),
    }
}

/// The whole file: a header row of labels, then the rows.
pub fn to_csv(labels: &[&str], rows: &[Vec<Cell>]) -> String {
    let mut lines = vec![labels.iter().map(|l| text_cell(l)).collect::<Vec<_>>().join(",")];
    lines.extend(rows.iter().map(|r| r.iter().map(cell).collect::<Vec<_>>().join(",")));
    format!("\u{FEFF}{}\r\n", lines.join("\r\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excel_friendly() {
        let csv = to_csv(
            &["Name", "Amount", "Count"],
            &[
                vec![Cell::text("Smith, J"), Cell::money(1234.5), Cell::Number(Some(3.0))],
                vec![Cell::text("=SUM(A1)"), Cell::Money(None), Cell::Number(Some(12.5))],
                vec![Cell::text("say \"hi\""), Cell::money(-0.125), Cell::Text(None)],
            ],
        );
        assert_eq!(csv, "\u{FEFF}Name,Amount,Count\r\n\"Smith, J\",1234.50,3\r\n'=SUM(A1),,12.5\r\n\"say \"\"hi\"\"\",-0.13,\r\n");
    }
}
