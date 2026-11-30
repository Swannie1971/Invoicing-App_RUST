//! Renders the sample documents in tools/pdf-sample/cases.json with DN Invoicing's PDF code,
//! for side-by-side comparison with the original app's (tools/js-pdf.mjs, tools/compare-pdfs.py).
//!
//!   cargo run -p inv-infra --example pdf_sample -- <out dir>

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use inv_core::lines::{Line, auto_tax, normalise_items, subtotal};
use inv_infra::pdf::invoice::{Business, Client, DocumentData, Kind, PaymentStatus, render};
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
            currency: s(&d["currency"]),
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
}
