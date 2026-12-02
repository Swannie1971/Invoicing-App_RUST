//! Payments: the list and recording a payment against an invoice (only invoices with something
//! still owed are offered, and the amount starts at what's owed). As in the original's
//! Payments tab.

use chrono::NaiveDate;
use egui::{RichText, TextEdit, Ui};
use egui_extras::{Column, TableBuilder};
use inv_core::dates::{format_stored, iso};
use inv_core::invoices::InvoiceStatus;
use inv_core::money::format_currency;
use inv_infra::store::invoices::{self, InvoiceBalance};
use inv_infra::store::payments::{self, METHODS, Payment, PaymentInput, method_label};
use inv_infra::store::{business, clients};

use super::common::{Answer, Confirm, amount_text, date_picker, matches, notice, page_header, parse_amount, search_box};
use crate::session::{Notice, Session};
use crate::theme::{self, icon};
use crate::widgets;

#[derive(Default)]
pub struct PaymentsPage {
    list: Option<(Vec<Payment>, String)>,
    search: String,
    form: Option<PaymentForm>,
    confirm: Option<Confirm<Act>>,
}

#[derive(Clone)]
enum Act {
    Delete(String),
    /// Record even though it's more than is owed.
    RecordAnyway,
}

struct PaymentForm {
    /// Invoices with something still owed, with the client's name.
    owing: Vec<(InvoiceBalance, String)>,
    invoice_id: String,
    amount: String,
    date: NaiveDate,
    method: String,
    reference: String,
    notes: String,
    date_format: String,
    error: Option<String>,
}

impl PaymentForm {
    /// `invoice_id`: an invoice to start with (e.g. from the invoice's menu).
    fn new(session: &Session, invoice_id: Option<&str>) -> Result<Self, String> {
        let db = session.db();
        let conn = db.conn();
        let names: std::collections::HashMap<String, String> = clients::all(conn).map_err(|e| e.to_string())?.into_iter().map(|c| (c.id, c.name)).collect();
        // Every invoice with something still owed (sent, overdue or part-paid)
        let owing: Vec<(InvoiceBalance, String)> = invoices::all_with_balances(conn)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|b| b.invoice.status != InvoiceStatus::Paid && b.balance_due > 0.0)
            .map(|b| {
                let name = names.get(&b.invoice.client_id).cloned().unwrap_or_default();
                (b, name)
            })
            .collect();
        let mut f = Self {
            owing,
            invoice_id: String::new(),
            amount: String::new(),
            date: chrono::Local::now().date_naive(),
            method: "bank_transfer".into(),
            reference: String::new(),
            notes: String::new(),
            date_format: business::get(conn).map_err(|e| e.to_string())?.date_format,
            error: None,
        };
        if let Some(id) = invoice_id {
            f.pick(id);
        }
        Ok(f)
    }

    /// Choosing an invoice suggests paying its whole balance (change it for a part payment).
    fn pick(&mut self, id: &str) {
        if let Some((b, _)) = self.owing.iter().find(|(b, _)| b.invoice.id == id) {
            self.invoice_id = id.to_string();
            self.amount = amount_text(b.balance_due);
        }
    }

    fn chosen(&self) -> Option<&InvoiceBalance> {
        self.owing.iter().map(|(b, _)| b).find(|b| b.invoice.id == self.invoice_id)
    }
}

impl PaymentsPage {
    pub fn refresh(&mut self) {
        self.list = None;
    }

    #[cfg(debug_assertions)]
    pub fn debug_open_form(&mut self, session: &Session) {
        // The first invoice that's owed something, already picked
        self.form = PaymentForm::new(session, None).ok().map(|mut f| {
            if let Some(id) = f.owing.first().map(|(b, _)| b.invoice.id.clone()) {
                f.pick(&id);
            }
            f
        });
    }

    pub fn show(&mut self, ui: &mut Ui, session: &Session, notices: &mut Vec<Notice>) {
        if self.list.is_none() {
            let db = session.db();
            match payments::all(db.conn()).and_then(|p| Ok((p, business::get(db.conn())?.date_format))) {
                Ok(v) => self.list = Some(v),
                Err(e) => notices.push(notice(format!("Couldn't read the payments: {e}"), true)),
            }
        }
        let (all, date_format) = self.list.clone().unwrap_or_default();

        page_header(ui, "Payments", |ui| {
            if ui.button(widgets::icon_text(icon::ADD, "Record payment")).clicked() {
                match PaymentForm::new(session, None) {
                    Ok(f) => self.form = Some(f),
                    Err(e) => notices.push(notice(e, true)),
                }
            }
        });
        search_box(ui, &mut self.search, "Search client, invoice or reference...");
        ui.add_space(8.0);

        if all.is_empty() {
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("No payments recorded yet").font(theme::strong(15.0)));
                ui.label(RichText::new("Record a payment when a client pays an invoice. The invoice is marked Paid once it's covered.").color(theme::MUTED));
            });
        } else {
            let shown: Vec<&Payment> = all
                .iter()
                .filter(|p| matches(&self.search, &[p.client_name.as_deref().unwrap_or(""), p.invoice_number.as_deref().unwrap_or(""), &p.reference, &p.notes]))
                .collect();
            ui.label(RichText::new(format!("{} of {}", shown.len(), all.len())).small().color(theme::FAINT));
            let mut delete = None;
            theme::card_frame().show(ui, |ui| {
                TableBuilder::new(ui)
                    .striped(true)
                    .column(Column::auto().at_least(90.0))
                    .column(Column::remainder().at_least(140.0))
                    .column(Column::auto().at_least(90.0))
                    .column(Column::auto().at_least(100.0))
                    .column(Column::auto().at_least(110.0))
                    .column(Column::remainder().at_least(120.0).clip(true))
                    .column(Column::exact(70.0))
                    .header(26.0, |mut h| {
                        for t in ["DATE", "CLIENT", "INVOICE", "AMOUNT", "METHOD", "REFERENCE", ""] {
                            h.col(|ui| {
                                ui.label(RichText::new(t).font(theme::strong(11.0)).color(theme::FAINT));
                            });
                        }
                    })
                    .body(|body| {
                        body.rows(34.0, shown.len(), |mut row| {
                            let p = shown[row.index()];
                            let cur = p.currency.as_deref().unwrap_or("ZAR");
                            row.col(|ui| {
                                ui.label(format_stored(&p.payment_date, &date_format));
                            });
                            row.col(|ui| {
                                ui.label(p.client_name.as_deref().unwrap_or("N/A"));
                            });
                            row.col(|ui| {
                                ui.label(p.invoice_number.as_deref().unwrap_or("N/A"));
                            });
                            row.col(|ui| {
                                ui.label(RichText::new(format_currency(p.amount, cur)).color(theme::GREEN));
                            });
                            row.col(|ui| {
                                ui.label(method_label(&p.method));
                            });
                            row.col(|ui| {
                                ui.label(if p.reference.is_empty() { "-" } else { &p.reference });
                            });
                            row.col(|ui| {
                                if ui.small_button(RichText::new("Delete").color(theme::RED)).clicked() {
                                    delete = Some(p.id.clone());
                                }
                            });
                        });
                    });
            });
            if let Some(id) = delete {
                self.confirm = Some(Confirm::new("Delete payment", "Are you sure you want to delete this payment?", "Delete", true, Act::Delete(id)));
            }
        }

        self.dialogs(ui, session, notices);
    }

    fn record(&mut self, session: &Session, notices: &mut Vec<Notice>) {
        let Some(form) = &mut self.form else { return };
        let input = PaymentInput {
            invoice_id: form.invoice_id.clone(),
            amount: parse_amount(&form.amount).unwrap_or(f64::NAN),
            payment_date: iso(form.date),
            method: form.method.clone(),
            reference: form.reference.trim().into(),
            notes: form.notes.trim().into(),
        };
        let today = chrono::Local::now().date_naive();
        match session.db().write(|tx| payments::create(tx, &input, today)) {
            Ok(_) => {
                notices.push(notice("Payment recorded", false));
                self.form = None;
                self.refresh();
            }
            Err(e) => form.error = Some(e.to_string()),
        }
    }

    fn dialogs(&mut self, ui: &mut Ui, session: &Session, notices: &mut Vec<Notice>) {
        if let Some(form) = &mut self.form {
            match payment_form(ui, form) {
                FormResult::Open => {}
                FormResult::Cancel => self.form = None,
                FormResult::Save => {
                    let (amount, owed, cur) = match form.chosen() {
                        Some(b) => (parse_amount(&form.amount), b.balance_due, b.invoice.currency.clone()),
                        None => {
                            form.error = Some("Choose the invoice that was paid".into());
                            return;
                        }
                    };
                    match amount {
                        Some(a) if a > 0.0 => {
                            if a > owed + 0.004 {
                                self.confirm = Some(Confirm::new(
                                    "Payment is more than owed",
                                    format!("That's more than the {} still owed on this invoice. Record {} anyway?", format_currency(owed, &cur), format_currency(a, &cur)),
                                    "Record anyway",
                                    false,
                                    Act::RecordAnyway,
                                ));
                            } else {
                                self.record(session, notices);
                            }
                        }
                        _ => form.error = Some("Enter the amount paid".into()),
                    }
                }
            }
        }
        if let Some(confirm) = &self.confirm {
            match confirm.show(ui) {
                Answer::Waiting => {}
                Answer::No => self.confirm = None,
                Answer::Yes(Act::RecordAnyway) => {
                    self.confirm = None;
                    self.record(session, notices);
                }
                Answer::Yes(Act::Delete(id)) => {
                    self.confirm = None;
                    let today = chrono::Local::now().date_naive();
                    match session.db().write(|tx| payments::delete(tx, &id, today)) {
                        Ok(()) => notices.push(notice("Payment deleted", false)),
                        Err(e) => notices.push(notice(e.to_string(), true)),
                    }
                    self.refresh();
                }
            }
        }
    }
}

enum FormResult {
    Open,
    Cancel,
    Save,
}

fn payment_form(ui: &mut Ui, form: &mut PaymentForm) -> FormResult {
    let mut result = FormResult::Open;
    let modal = egui::Modal::new(egui::Id::unique("payment-form")).show(ui.ctx(), |ui| {
        ui.set_width(560.0);
        ui.label(RichText::new("Record payment").font(theme::strong(18.0)));
        ui.add_space(10.0);
        if form.owing.is_empty() {
            ui.label(RichText::new("No invoices are waiting for payment.").color(theme::MUTED));
        }
        egui::Grid::new("payment-grid").num_columns(2).spacing([12.0, 9.0]).show(ui, |ui| {
            ui.label("Invoice *");
            let label = |b: &InvoiceBalance, name: &str| {
                let cur = &b.invoice.currency;
                let owed = if b.amount_paid > 0.0 {
                    format!("{} still due of {}", format_currency(b.balance_due, cur), format_currency(b.invoice.total, cur))
                } else {
                    format!("{} due", format_currency(b.invoice.total, cur))
                };
                format!("{} - {name} - {owed}", b.invoice.number)
            };
            let selected = form.owing.iter().find(|(b, _)| b.invoice.id == form.invoice_id).map(|(b, n)| label(b, n)).unwrap_or_else(|| "Select invoice...".into());
            let mut pick = None;
            egui::ComboBox::from_id_salt("pay-invoice").width(400.0).selected_text(selected).show_ui(ui, |ui| {
                for (b, name) in &form.owing {
                    if ui.selectable_label(b.invoice.id == form.invoice_id, label(b, name)).clicked() {
                        pick = Some(b.invoice.id.clone());
                    }
                }
            });
            if let Some(id) = pick {
                form.pick(&id);
            }
            ui.end_row();
            ui.label("Amount *");
            ui.add(TextEdit::singleline(&mut form.amount).desired_width(140.0).hint_text("0.00"));
            ui.end_row();
            ui.label("Date *");
            date_picker(ui, &mut form.date, "pay-date", &form.date_format.clone());
            ui.end_row();
            ui.label("Method");
            egui::ComboBox::from_id_salt("pay-method").width(200.0).selected_text(method_label(&form.method).to_string()).show_ui(ui, |ui| {
                for m in METHODS {
                    ui.selectable_value(&mut form.method, m.to_string(), method_label(m));
                }
            });
            ui.end_row();
            ui.label("Reference");
            ui.add(TextEdit::singleline(&mut form.reference).desired_width(400.0).hint_text("e.g. bank reference or cheque number"));
            ui.end_row();
            ui.label("Notes");
            ui.add(TextEdit::multiline(&mut form.notes).desired_width(400.0).desired_rows(2));
            ui.end_row();
        });
        if let Some(e) = &form.error {
            ui.add_space(6.0);
            ui.label(RichText::new(e).color(theme::RED));
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(!form.owing.is_empty(), egui::Button::new(RichText::new("Record payment").font(theme::strong(14.0)))).clicked() {
                result = FormResult::Save;
            }
            if ui.button("Cancel").clicked() {
                result = FormResult::Cancel;
            }
        });
    });
    if modal.should_close() && matches!(result, FormResult::Open) {
        result = FormResult::Cancel;
    }
    result
}
