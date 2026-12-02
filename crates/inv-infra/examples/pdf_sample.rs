//! Renders the sample documents in tools/pdf-sample/cases.json with DN Invoicing's PDF code,
//! for side-by-side comparison with the original app's (tools/js-pdf.mjs, tools/compare-pdfs.py).
//!
//!   cargo run -p inv-infra --example pdf_sample -- <out dir>

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use inv_core::lines::{Line, auto_tax, normalise_items, subtotal};
use inv_infra::pdf::common::{Business, Client};
use inv_infra::pdf::invoice::{DocumentData, Kind, PaymentStatus, render};
use inv_infra::pdf::price_check::{self, PriceItem};
use inv_infra::pdf::statement::{self, StatementCreditNote, StatementInvoice, StatementPayment};
use serde_json::Value;

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn line(v: &Value) -> Line {
    Line {
        description: s(&v["description"]),
        quantity: v["quantity"].as_f64().unwrap_or(0.0),
        rate: v["rate"].as_f64().unwrap_or(0.0),
        taxable: v["taxable"].as_bool().unwrap_or(true),
        is_discount: v["isDiscount"].as_bool().unwrap_or(false),
        discount_percent: v["discountPercent"].as_f64(),
        unit: v["unit"].as_str().map(str::to_string),
        service_id: v["serviceId"].as_str().map(str::to_string),
        ..Default::default()
    }
}

/// The sample's currency, or PDF_SAMPLE_CURRENCY (e.g. GBP) to see other symbols.
fn currency(v: &Value) -> String {
    std::env::var("PDF_SAMPLE_CURRENCY").unwrap_or_else(|_| s(v))
}

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "pdf-compare".into()));
    std::fs::create_dir_all(&out).unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/pdf-sample");
    let sample: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("cases.json")).unwrap()).unwrap();
    let b = &sample["business"];
    let c = &sample["client"];
    let client = Client { name: s(&c["name"]), company: s(&c["company"]), email: s(&c["email"]), address: s(&c["address"]) };
    let pictures: HashMap<String, Vec<u8>> = sample["pictures"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, file)| (id.clone(), std::fs::read(dir.join(file.as_str().unwrap())).unwrap()))
        .collect();

    for case in sample["cases"].as_array().unwrap() {
        let business = Business {
            name: s(&b["name"]),
            address: s(&b["address"]),
            email: s(&b["email"]),
            phone: s(&b["phone"]),
            logo: Some(std::fs::read(dir.join("logo.png")).unwrap()),
            background: case["background"].as_bool().unwrap_or(false).then(|| std::fs::read(dir.join("background.png")).unwrap()),
            payment_details: s(&b["payment_details"]),
            currency: currency(&b["currency"]),
            tax_enabled: b["tax_enabled"].as_bool().unwrap_or(false),
            tax_name: s(&b["tax_name"]),
            date_format: s(&b["date_format"]),
            invoice_pictures: b["invoice_pictures"].as_bool().unwrap_or(false),
            quote_pictures: b["quote_pictures"].as_bool().unwrap_or(false),
        };
        let d = &case["doc"];
        let items = normalise_items(&d["items"].as_array().unwrap().iter().map(line).collect::<Vec<_>>());
        let sub = subtotal(&items);
        let tax = auto_tax(&items, 15.0);
        let data = DocumentData {
            number: s(&d["number"]),
            date: s(&d["date"]),
            due_date: s(&d["dueDate"]),
            currency: currency(&d["currency"]),
            subtotal: sub,
            tax,
            total: sub + tax,
            items,
            status: s(&d["status"]),
            notes: s(&d["notes"]),
            site: s(&d["site"]),
        };
        let kind = match case["kind"].as_str().unwrap() {
            "invoice" => Kind::Invoice {
                payment: case.get("payment").map(|p| PaymentStatus {
                    total_paid: p["totalPaid"].as_f64().unwrap_or(0.0),
                    total_credited: p["totalCredited"].as_f64().unwrap_or(0.0),
                }),
            },
            "quote" => Kind::Quote,
            _ => Kind::CreditNote { for_invoice: s(&case["forInvoice"]) },
        };
        let bytes = render(&kind, &data, &client, &business, &pictures);
        let name = format!("{}.rust.pdf", case["name"].as_str().unwrap());
        std::fs::write(out.join(&name), bytes).unwrap();
        println!("{name}");
    }

    // Statement and price check (they print today's date)
    let today = inv_core::dates::today();
    let business = Business {
        name: s(&b["name"]),
        address: s(&b["address"]),
        email: s(&b["email"]),
        phone: s(&b["phone"]),
        logo: Some(std::fs::read(dir.join("logo.png")).unwrap()),
        payment_details: s(&b["payment_details"]),
        currency: currency(&b["currency"]),
        date_format: s(&b["date_format"]),
        ..Default::default()
    };
    let st = &sample["statement"];
    let invoices: Vec<StatementInvoice> = st["invoices"].as_array().unwrap().iter().map(|i| StatementInvoice {
        id: s(&i["id"]), number: s(&i["number"]), date: s(&i["date"]), due_date: s(&i["dueDate"]),
        status: s(&i["status"]), total: i["total"].as_f64().unwrap(), currency: currency(&i["currency"]),
    }).collect();
    let payments: Vec<StatementPayment> = st["payments"].as_array().unwrap().iter().map(|p| StatementPayment {
        invoice_id: s(&p["invoiceId"]), invoice_number: p["invoiceNumber"].as_str().map(str::to_string),
        payment_date: s(&p["paymentDate"]), method: s(&p["method"]), reference: s(&p["reference"]),
        amount: p["amount"].as_f64().unwrap(),
    }).collect();
    let credits: Vec<StatementCreditNote> = st["creditNotes"].as_array().unwrap().iter().map(|n| StatementCreditNote {
        invoice_id: s(&n["invoiceId"]), number: s(&n["number"]), invoice_number: n["invoiceNumber"].as_str().map(str::to_string),
        date: s(&n["date"]), total: n["total"].as_f64().unwrap(),
    }).collect();
    std::fs::write(out.join("statement.rust.pdf"), statement::render(&client, &invoices, &payments, &credits, &business, today)).unwrap();
    let plain = Client { address: String::new(), ..client.clone() };
    let with_bg = Business { background: Some(std::fs::read(dir.join("background.png")).unwrap()), ..business.clone() };
    std::fs::write(out.join("statement-background.rust.pdf"), statement::render(&plain, &invoices[..3], &[], &[], &with_bg, today)).unwrap();
    let items: Vec<PriceItem> = sample["priceCheck"].as_array().unwrap().iter().map(|i| PriceItem {
        name: s(&i["name"]), description: s(&i["description"]), unit: s(&i["unit"]), cost: i["cost"].as_f64(),
    }).collect();
    std::fs::write(out.join("price-check.rust.pdf"), price_check::render(&items, &business, today)).unwrap();
    println!("statement.rust.pdf, statement-background.rust.pdf, price-check.rust.pdf");

    // Long details (Rust only, checked by eye): a business name and addresses that wrap. The
    // original let these overlap; DN Invoicing moves the lines below down instead.
    let long_business = Business {
        name: "Sample Security & Networks International".into(),
        address: ["Unit 4, Example Business Park", "120 Example Road", "Springfield, IL 62704"].join("\n"),
        ..business.clone()
    };
    let long_client = Client { address: ["77 Test Avenue, Suite 400", "Riverside, CA 92501"].join("\n"), ..client.clone() };
    std::fs::write(out.join("long-statement.rust.pdf"), statement::render(&long_client, &invoices[..4], &[], &[], &long_business, today)).unwrap();
    std::fs::write(out.join("long-price-check.rust.pdf"), price_check::render(&items[..5], &long_business, today)).unwrap();
    let data = DocumentData {
        number: "INV-0100".into(), date: "2026-11-30".into(), due_date: "2026-12-30".into(), currency: currency(&Value::from("USD")),
        items: vec![Line::item("Camera", 2.0, 100.0)], subtotal: 200.0, tax: 30.0, total: 230.0,
        status: "sent".into(), site: "Main office".into(), ..Default::default()
    };
    std::fs::write(out.join("long-invoice.rust.pdf"),
        render(&Kind::Invoice { payment: None }, &data, &long_client, &long_business, &HashMap::new())).unwrap();
    println!("long-statement.rust.pdf, long-price-check.rust.pdf, long-invoice.rust.pdf (no reference)");
}
