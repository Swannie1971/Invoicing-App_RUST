//! Checks the Rust rules against thousands of cases worked out by the original Invoicing App's
//! own JavaScript (`tests/fixtures/js_reference.json`, made by `tools/js-fixtures.mjs`).
//! Every figure must match exactly, not just to the cent.

use chrono::NaiveDate;
use inv_core::credit::{CreditedInvoice, creditable_amount, full_credit, part_credit_auto_tax};
use inv_core::dates::{add_months_js, add_years_js};
use inv_core::invoices::InvoiceStatus;
use inv_core::lines::{Line, auto_tax, normalise_items, subtotal};
use inv_core::money::{round_cents, to_fixed_2};
use inv_core::quotes::{DepositRequest, DepositTaken, QuoteFigures, deposit_invoice, full_invoice};
use serde_json::Value;

fn fixture() -> Value {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/js_reference.json"))
        .expect("fixture missing: run `bun tools/js-fixtures.mjs`");
    serde_json::from_str(&text).unwrap()
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn opt_num(v: &Value) -> Option<f64> {
    v.as_f64()
}

/// A line as the JavaScript passed it in (form input or an already normalised line).
fn line(v: &Value) -> Line {
    Line {
        description: v["description"].as_str().unwrap_or("").to_string(),
        quantity: num(&v["quantity"]),
        rate: num(&v["rate"]),
        amount: num(&v["amount"]),
        taxable: v["taxable"].as_bool().unwrap_or(true),
        is_discount: v["isDiscount"].as_bool().unwrap_or(false),
        discount_percent: opt_num(&v["discountPercent"]),
        ..Default::default()
    }
}

fn lines(v: &Value) -> Vec<Line> {
    v.as_array().unwrap().iter().map(line).collect()
}

#[test]
fn rounding_matches_javascript() {
    let f = fixture();
    for case in f["rounding"].as_array().unwrap() {
        let x = num(&case["x"]);
        assert_eq!(round_cents(x), num(&case["cents"]), "Math.round({x} * 100) / 100");
        assert_eq!(to_fixed_2(x), case["fixed"].as_str().unwrap(), "({x}).toFixed(2)");
    }
}

#[test]
fn lines_and_tax_match_javascript() {
    let f = fixture();
    for case in f["lines"].as_array().unwrap() {
        let got = normalise_items(&lines(&case["items"]));
        let want = case["lines"].as_array().unwrap();
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert_eq!(g.amount, num(&w["amount"]), "{case}");
            assert_eq!(g.rate, num(&w["rate"]), "{case}");
            assert_eq!(g.discount_percent, opt_num(&w["discountPercent"]), "{case}");
        }
        let tax = auto_tax(&got, num(&case["taxRate"]));
        assert_eq!(subtotal(&got), num(&case["subtotal"]), "{case}");
        assert_eq!(tax, num(&case["tax"]), "{case}");
        assert_eq!(subtotal(&got) + tax, num(&case["total"]), "{case}");
    }
}

#[test]
fn deposits_and_final_invoices_match_javascript() {
    let f = fixture();
    let mut checked = 0;
    for case in f["deposits"].as_array().unwrap() {
        let items = lines(&case["lines"]);
        let q = &case["quote"];
        let quote = QuoteFigures {
            number: "QUO-0001",
            items: &items,
            subtotal: num(&q["subtotal"]),
            tax: num(&q["tax"]),
            total: num(&q["total"]),
            notes: "",
        };
        let request = match case["request"].get("percent") {
            Some(p) => DepositRequest::Percent(num(p)),
            None => DepositRequest::Amount(num(&case["request"]["amount"])),
        };
        let result = deposit_invoice(&quote, request, None);
        if case.get("error").is_some() {
            assert!(result.is_err(), "{case}");
            continue;
        }
        let dep = result.unwrap();
        let d = &case["deposit"];
        assert_eq!((dep.subtotal, dep.tax, dep.total), (num(&d["subtotal"]), num(&d["tax"]), num(&d["total"])), "{case}");

        let fin = full_invoice(&quote, Some(DepositTaken { number: "INV-0001", subtotal: dep.subtotal, tax: dep.tax }));
        let w = &case["final"];
        assert_eq!(fin.items.last().unwrap().amount, num(&w["lessDeposit"]), "{case}");
        assert_eq!((fin.subtotal, fin.tax, fin.total), (num(&w["subtotal"]), num(&w["tax"]), num(&w["total"])), "{case}");
        // And the promise the deposit flow makes: deposit + final = quote, to the cent. The
        // reference keeps a fraction of a cent on lines like 7.5 x 1448.55 = 10864.125; then
        // the quote total isn't whole cents and the two invoices can differ from it by one cent.
        let gap = (round_cents(dep.total + fin.total) - round_cents(quote.total)).abs();
        let whole_cents = round_cents(quote.subtotal) == quote.subtotal;
        if whole_cents {
            assert_eq!(gap, 0.0, "{case}");
        } else {
            assert!(gap < 0.0101, "{case}");
        }
        checked += 1;
    }
    assert!(checked > 300, "only {checked} deposit cases");
}

#[test]
fn credit_notes_match_javascript() {
    let f = fixture();
    for case in f["credits"].as_array().unwrap() {
        let items = lines(&case["lines"]);
        let i = &case["invoice"];
        let inv = CreditedInvoice {
            number: "INV-0001",
            status: InvoiceStatus::Sent,
            items: &items,
            subtotal: num(&i["subtotal"]),
            tax: num(&i["tax"]),
            total: num(&i["total"]),
            already_credited: num(&case["already"]),
        };
        assert_eq!(creditable_amount(inv.total, inv.already_credited), num(&case["creditable"]), "{case}");
        let full = full_credit(&inv);
        assert_eq!((full.subtotal, full.tax), (num(&case["full"]["subtotal"]), num(&case["full"]["tax"])), "{case}");
        let part = lines(&case["part"]);
        let tax_enabled = case["taxEnabled"].as_bool().unwrap();
        assert_eq!(part_credit_auto_tax(&part, tax_enabled, 15.0, &inv), num(&case["partTax"]), "{case}");
    }
}

#[test]
fn month_and_year_steps_match_javascript() {
    let f = fixture();
    let date = |v: &Value| NaiveDate::parse_from_str(v.as_str().unwrap(), "%Y-%m-%d").unwrap();
    for case in f["months"].as_array().unwrap() {
        let start = date(&case["start"]);
        let n = case["n"].as_i64().unwrap();
        assert_eq!(add_months_js(start, n), date(&case["months"]), "{case}");
        assert_eq!(add_years_js(start, n), date(&case["years"]), "{case}");
    }
}
