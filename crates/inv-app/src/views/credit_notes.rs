//! Credit notes: the list (view, email, delete with a warning if it was emailed) and issuing
//! one against a sent invoice, in full or in part. As in the original's Credit notes tab.

use std::collections::HashMap;

use chrono::NaiveDate;
use egui::{RichText, TextEdit, Ui};
use egui_extras::Column;
use inv_core::credit::{self as rules, CreditedInvoice};
use inv_core::dates::{format_stored, iso};
use inv_core::invoices::InvoiceStatus;
use inv_core::money::{format_currency, round_cents};
use inv_core::numbering::DocKind;
use inv_infra::store::business::{self, BusinessInfo};
use inv_infra::store::credit_notes::{self, CreditInput, CreditNote};
use inv_infra::store::invoices::{self, InvoiceBalance};
use inv_infra::store::services::{self, Service};
use inv_infra::store::{clients, numbers};

use super::common::{Answer, Confirm, EmailDialog, EmailFor, EmailResult, amount_text, date_picker, matches, notice, open_pdf, page_header, parse_amount, search_box};
use super::lines::LineEditor;
use crate::session::{Notice, Session};
use crate::theme::{self, icon};
use crate::widgets;

#[derive(Default)]
pub struct CreditNotesPage {
    list: Option<Loaded>,
    search: String,
    form: Option<CreditForm>,
    confirm: Option<Confirm<String>>,
    email: Option<EmailDialog>,
}

#[derive(Clone)]
struct Loaded {
    notes: Vec<CreditNote>,
    names: HashMap<String, String>,
    date_format: String,
}

struct CreditForm {
    /// Sent, overdue or paid invoices with something left to credit, with the client's name.
    eligible: Vec<(InvoiceBalance, String)>,
    invoice_id: String,
    number: String,
    date: NaiveDate,
    reason: String,
    full: bool,
    lines: LineEditor,
    tax: String,
    business: BusinessInfo,
    services: Vec<Service>,
    error: Option<String>,
}

impl CreditForm {
    fn new(session: &Session, invoice_id: Option<&str>) -> Result<Self, String> {
        let db = session.db();
        let conn = db.conn();
        let names: HashMap<String, String> = clients::all(conn).map_err(|e| e.to_string())?.into_iter().map(|c| (c.id, c.name)).collect();
        let eligible: Vec<(InvoiceBalance, String)> = invoices::all_with_balances(conn)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|b| b.invoice.status != InvoiceStatus::Draft && b.invoice.total - b.amount_credited > 0.004)
            .map(|b| {
                let n = names.get(&b.invoice.client_id).cloned().unwrap_or_else(|| "Unknown".into());
                (b, n)
            })
            .collect();
        if eligible.is_empty() {
            return Err("There are no sent invoices to credit. Draft invoices can simply be edited or deleted.".into());
        }
        let invoice_id = invoice_id.filter(|id| eligible.iter().any(|(b, _)| b.invoice.id == *id)).unwrap_or_default().to_string();
        Ok(Self {
            eligible,
            invoice_id,
            number: numbers::peek(conn, DocKind::CreditNote).map_err(|e| e.to_string())?.0,
            date: chrono::Local::now().date_naive(),
            reason: String::new(),
            full: true,
            lines: LineEditor::simple(),
            tax: String::new(),
            business: business::get(conn).map_err(|e| e.to_string())?,
            services: services::all(conn).map_err(|e| e.to_string())?,
            error: None,
        })
    }

    fn chosen(&self) -> Option<&InvoiceBalance> {
        self.eligible.iter().map(|(b, _)| b).find(|b| b.invoice.id == self.invoice_id)
    }
}

/// The invoice as the credit rules see it.
fn credited(b: &InvoiceBalance) -> CreditedInvoice<'_> {
    CreditedInvoice {
        number: &b.invoice.number,
        status: b.invoice.status,
        items: &b.invoice.items,
        subtotal: b.invoice.subtotal,
        tax: b.invoice.tax,
        total: b.invoice.total,
        already_credited: b.amount_credited,
    }
}

impl CreditNotesPage {
    pub fn refresh(&mut self) {
        self.list = None;
    }

    #[cfg(debug_assertions)]
    pub fn debug_open_form(&mut self, session: &Session) {
        // A part credit of the first eligible invoice, with its first line added
        self.form = CreditForm::new(session, None).ok().map(|mut f| {
            if let Some(b) = f.eligible.first().map(|(b, _)| b.clone()) {
                f.invoice_id = b.invoice.id.clone();
                f.full = false;
                f.reason = "Returned one camera".into();
                if let Some(item) = b.invoice.items.iter().find(|i| !i.is_discount) {
                    f.lines.push_line(item, &f.services);
                }
            }
            f
        });
    }

    /// Opens "Issue credit note" for an invoice (from the Invoices page).
    pub fn issue_for(&mut self, session: &Session, invoice_id: &str, notices: &mut Vec<Notice>) {
        match CreditForm::new(session, Some(invoice_id)) {
            Ok(f) => self.form = Some(f),
            Err(e) => notices.push(notice(e, true)),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, session: &Session, notices: &mut Vec<Notice>) {
        if self.list.is_none() {
            let db = session.db();
            let conn = db.conn();
            let loaded = (|| -> inv_infra::store::Result<Loaded> {
                Ok(Loaded {
                    notes: credit_notes::all(conn)?,
                    names: clients::all(conn)?.into_iter().map(|c| (c.id, c.name)).collect(),
                    date_format: business::get(conn)?.date_format,
                })
            })();
            match loaded {
                Ok(l) => self.list = Some(l),
                Err(e) => notices.push(notice(format!("Couldn't read the credit notes: {e}"), true)),
            }
        }
        let Some(loaded) = self.list.clone() else { return };

        page_header(ui, "Credit notes", |ui| {
            if ui.button(widgets::icon_text(icon::ADD, "Issue credit note")).clicked() {
                match CreditForm::new(session, None) {
                    Ok(f) => self.form = Some(f),
                    Err(e) => notices.push(notice(e, true)),
                }
            }
        });
        search_box(ui, &mut self.search, "Search number, invoice, client, amount or reason...");
        ui.add_space(8.0);

        if loaded.notes.is_empty() {
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("No credit notes").font(theme::strong(15.0)));
                ui.label(RichText::new("Issue one from an invoice's menu, or with Issue credit note above.").color(theme::MUTED));
            });
        } else {
            let fmt = |d: &str| format_stored(d, &loaded.date_format);
            let shown: Vec<&CreditNote> = loaded
                .notes
                .iter()
                .filter(|n| {
                    let total = inv_core::money::to_fixed_2(n.total);
                    matches(&self.search, &[&n.number, n.invoice_number.as_deref().unwrap_or(""), loaded.names.get(&n.client_id).map_or("", |s| s), &total, &n.reason])
                })
                .collect();
            ui.label(RichText::new(format!("{} of {}", shown.len(), loaded.notes.len())).small().color(theme::FAINT));
            enum Act {
                Pdf(String),
                Email(String),
                Delete(CreditNote),
            }
            let mut act = None;
            super::common::list_card(ui, |ui| {
                super::common::table(ui)
                    .striped(true)
                    .column(Column::auto().at_least(90.0))
                    .column(Column::auto().at_least(90.0))
                    .column(Column::remainder().at_least(130.0).clip(true))
                    .column(Column::auto().at_least(85.0))
                    .column(Column::auto().at_least(95.0))
                    .column(Column::remainder().at_least(120.0).clip(true))
                    .column(Column::exact(200.0))
                    .header(26.0, |mut h| {
                        for t in ["CREDIT NOTE", "INVOICE", "CLIENT", "DATE", "AMOUNT", "REASON", ""] {
                            h.col(|ui| {
                                ui.label(RichText::new(t).font(theme::strong(11.0)).color(theme::FAINT));
                            });
                        }
                    })
                    .body(|body| {
                        body.heterogeneous_rows(shown.iter().map(|n| if n.emailed_at.is_some() { 52.0 } else { 36.0 }), |mut row| {
                            let n = shown[row.index()];
                            row.col(|ui| {
                                ui.label(RichText::new(&n.number).font(theme::strong(13.5)));
                            });
                            row.col(|ui| {
                                ui.label(n.invoice_number.as_deref().unwrap_or("-"));
                            });
                            row.col(|ui| {
                                ui.label(loaded.names.get(&n.client_id).map_or("Unknown", |s| s));
                            });
                            row.col(|ui| {
                                ui.label(fmt(&n.date));
                            });
                            row.col(|ui| {
                                ui.label(RichText::new(format_currency(n.total, &n.currency)).color(theme::VIOLET));
                            });
                            row.col(|ui| {
                                super::common::stack(ui, n.emailed_at.is_some(), |ui| {
                                    ui.label(&n.reason);
                                    if let Some(e) = &n.emailed_at {
                                        ui.label(RichText::new(format!("Emailed {}", fmt(e))).small().color(theme::MUTED));
                                    }
                                });
                            });
                            row.col(|ui| {
                                ui.horizontal(|ui| {
                                    if ui.small_button("PDF").clicked() {
                                        act = Some(Act::Pdf(n.id.clone()));
                                    }
                                    if ui.small_button("Email").clicked() {
                                        act = Some(Act::Email(n.id.clone()));
                                    }
                                    if ui.small_button(RichText::new("Delete").color(theme::RED)).clicked() {
                                        act = Some(Act::Delete(n.clone()));
                                    }
                                });
                            });
                        });
                    });
            });
            match act {
                None => {}
                Some(Act::Pdf(id)) => {
                    let pdf = inv_infra::documents::credit_note(session.db().conn(), &session.dir, &id);
                    if let Err(e) = pdf.map_err(|e| e.to_string()).and_then(|p| open_pdf(&p)) {
                        notices.push(notice(e, true));
                    }
                }
                Some(Act::Email(id)) => match EmailDialog::open(session, "Email credit note", EmailFor::CreditNote { id }) {
                    Ok(d) => self.email = Some(d),
                    Err(e) => notices.push(notice(e, true)),
                },
                Some(Act::Delete(n)) => {
                    // Already sent: the client keeps the PDF, so they should be told it's cancelled
                    let warning = n
                        .emailed_at
                        .as_deref()
                        .map(|e| format!(" Note: this credit note was emailed to the client on {}. They will still have it, so let them know it's been cancelled.", fmt(e)))
                        .unwrap_or_default();
                    let title = if n.emailed_at.is_some() { "Delete an emailed credit note?" } else { "Delete credit note" };
                    let message = format!(
                        "Delete credit note {}? The amount it credited will be owed again on invoice {}.{warning}",
                        n.number,
                        n.invoice_number.as_deref().unwrap_or("")
                    );
                    self.confirm = Some(Confirm::new(title, message, "Delete", true, n.id.clone()));
                }
            }
        }
        self.dialogs(ui, session, notices);
    }

    fn dialogs(&mut self, ui: &mut Ui, session: &Session, notices: &mut Vec<Notice>) {
        if let Some(form) = &mut self.form {
            match credit_form(ui, form) {
                FormResult::Open => {}
                FormResult::Cancel => self.form = None,
                FormResult::Save(input) => {
                    let today = chrono::Local::now().date_naive();
                    match session.db().write(|tx| credit_notes::create(tx, &input, today)) {
                        Ok(n) => {
                            notices.push(notice(format!("Credit note {} issued against invoice {}", n.number, n.invoice_number.unwrap_or_default()), false));
                            self.form = None;
                            self.refresh();
                        }
                        Err(e) => form.error = Some(e.to_string()),
                    }
                }
            }
        }
        if let Some(confirm) = &self.confirm {
            match confirm.show(ui) {
                Answer::Waiting => {}
                Answer::No => self.confirm = None,
                Answer::Yes(id) => {
                    self.confirm = None;
                    let today = chrono::Local::now().date_naive();
                    match session.db().write(|tx| credit_notes::delete(tx, &id, today)) {
                        Ok(n) => notices.push(notice(format!("Credit note {} deleted", n.number), false)),
                        Err(e) => notices.push(notice(e.to_string(), true)),
                    }
                    self.refresh();
                }
            }
        }
        if let Some(email) = &mut self.email {
            match email.show(ui, session) {
                EmailResult::Open => {}
                EmailResult::Closed => self.email = None,
                EmailResult::Sent(message) => {
                    notices.push(notice(message, false));
                    self.email = None;
                    self.refresh();
                }
            }
        }
    }
}

enum FormResult {
    Open,
    Cancel,
    Save(CreditInput),
}

fn credit_form(ui: &mut Ui, form: &mut CreditForm) -> FormResult {
    let mut result = FormResult::Open;
    let max_height = ui.ctx().content_rect().height() * 0.85;
    egui::Modal::new(egui::Id::unique("credit-form")).show(ui.ctx(), |ui| {
        ui.set_width(1000.0);
        ui.label(RichText::new("Issue credit note").font(theme::strong(18.0)));
        ui.add_space(10.0);
        egui::ScrollArea::vertical().max_height(max_height).min_scrolled_height(max_height.min(640.0)).auto_shrink([false, true]).show(ui, |ui| {
            let before = form.invoice_id.clone();
            egui::Grid::new("credit-head").num_columns(2).spacing([12.0, 9.0]).show(ui, |ui| {
                ui.label("Invoice *");
                let label = |b: &InvoiceBalance, name: &str| format!("{} - {name} - {}", b.invoice.number, format_currency(b.invoice.total, &b.invoice.currency));
                let selected = form.eligible.iter().find(|(b, _)| b.invoice.id == form.invoice_id).map(|(b, n)| label(b, n)).unwrap_or_else(|| "Select invoice...".into());
                egui::ComboBox::from_id_salt("credit-invoice").width(420.0).selected_text(selected).show_ui(ui, |ui| {
                    for (b, name) in &form.eligible {
                        ui.selectable_value(&mut form.invoice_id, b.invoice.id.clone(), label(b, name));
                    }
                });
                ui.end_row();
                ui.label("Credit note number *");
                ui.add(TextEdit::singleline(&mut form.number).desired_width(150.0));
                ui.end_row();
                ui.label("Date *");
                let fmt = form.business.date_format.clone();
                date_picker(ui, &mut form.date, "credit-date", &fmt);
                ui.end_row();
                ui.label("Reason *");
                ui.add(TextEdit::singleline(&mut form.reason).desired_width(600.0).char_limit(300).hint_text("e.g. Refund for cancelled booking, returned item, billing error"));
                ui.end_row();
            });
            if form.invoice_id != before {
                // A different invoice: the part lines start again
                form.lines = LineEditor::simple();
                form.tax.clear();
            }

            let Some(b) = form.chosen().cloned() else {
                ui.add_space(8.0);
                ui.label(RichText::new("Choose the invoice to credit.").color(theme::MUTED));
                form_buttons(ui, form, &mut result, None);
                return;
            };
            let cur = b.invoice.currency.clone();
            let mut info = vec![format!("Invoice total {}", format_currency(b.invoice.total, &cur))];
            if b.amount_paid > 0.0 {
                info.push(format!("paid {}", format_currency(b.amount_paid, &cur)));
            }
            if b.amount_credited > 0.0 {
                info.push(format!("already credited {}", format_currency(b.amount_credited, &cur)));
            }
            ui.label(RichText::new(info.join(" · ")).color(theme::MUTED));
            ui.add_space(8.0);

            let available = round_cents(b.invoice.total - b.amount_credited);
            let full_label = if b.amount_credited > 0.0 { format!("Credit the {} that's left", format_currency(available, &cur)) } else { format!("Credit all {}", format_currency(b.invoice.total, &cur)) };
            ui.horizontal(|ui| {
                ui.radio_value(&mut form.full, true, RichText::new(format!("Full invoice: {full_label}")).font(theme::strong(13.5)));
                ui.add_space(20.0);
                ui.radio_value(&mut form.full, false, RichText::new("Part of the invoice: choose the lines or amount").font(theme::strong(13.5)));
            });
            ui.add_space(8.0);

            let inv = credited(&b);
            let has_tax = rules::credit_has_tax(b.invoice.tax, form.business.tax_enabled);
            let (subtotal, tax) = if form.full {
                let plan = rules::full_credit(&inv);
                egui::Grid::new("credit-full").num_columns(4).striped(true).spacing([24.0, 6.0]).show(ui, |ui| {
                    for t in ["CREDITED", "QTY", "RATE", "AMOUNT"] {
                        ui.label(RichText::new(t).font(theme::strong(11.0)).color(theme::FAINT));
                    }
                    ui.end_row();
                    for l in &plan.lines {
                        let desc = match (l.is_discount, l.discount_percent) {
                            (true, Some(p)) => format!("{} ({}%)", l.description, inv_core::csv::js_number(p)),
                            _ => l.description.clone(),
                        };
                        ui.label(desc);
                        ui.label(if l.is_discount { String::new() } else { format!("{}{}", inv_core::csv::js_number(l.quantity), l.unit.as_deref().map(|u| format!(" {u}")).unwrap_or_default()) });
                        ui.label(if l.is_discount { String::new() } else { format_currency(l.rate, &cur) });
                        ui.label(format_currency(l.amount, &cur));
                        ui.end_row();
                    }
                });
                (plan.subtotal, plan.tax)
            } else {
                ui.horizontal(|ui| {
                    ui.label("Add a line from the invoice:");
                    egui::ComboBox::from_id_salt("credit-pick").width(360.0).selected_text("Choose a line...").show_ui(ui, |ui| {
                        for item in b.invoice.items.iter().filter(|i| !i.is_discount) {
                            if ui.button(format!("{} ({} x {})", item.description, inv_core::csv::js_number(item.quantity), format_currency(item.rate, &cur))).clicked() {
                                form.lines.push_line(item, &form.services);
                                ui.close();
                            }
                        }
                    });
                });
                ui.add_space(6.0);
                let mut no_costs = false;
                let changed = form.lines.show(ui, "credit", &form.services, &cur, &mut no_costs);
                let lines = form.lines.lines();
                let sub = inv_core::lines::subtotal(&lines);
                // The tax follows the lines (until it's typed over)
                if changed || form.tax.is_empty() {
                    let t = rules::part_credit_auto_tax(&lines, form.business.tax_enabled, form.business.tax_rate, &inv);
                    form.tax = amount_text(t);
                }
                (sub, if has_tax { parse_amount(&form.tax).unwrap_or(0.0) } else { 0.0 })
            };

            ui.add_space(10.0);
            let total = round_cents(subtotal + tax);
            egui::Grid::new("credit-totals").num_columns(2).spacing([24.0, 6.0]).min_col_width(110.0).show(ui, |ui| {
                ui.label(RichText::new("Subtotal").color(theme::MUTED));
                ui.label(format_currency(subtotal, &cur));
                ui.end_row();
                if has_tax {
                    ui.label(RichText::new("Tax").color(theme::MUTED));
                    if form.full {
                        ui.label(format_currency(tax, &cur));
                    } else {
                        ui.add(TextEdit::singleline(&mut form.tax).desired_width(100.0));
                    }
                    ui.end_row();
                }
                ui.label(RichText::new("Credit").color(theme::MUTED));
                ui.label(RichText::new(format_currency(total, &cur)).font(theme::strong(16.0)).color(theme::VIOLET));
                ui.end_row();
            });
            let too_much = total > available + 0.004;
            if too_much {
                ui.label(RichText::new(format!("That's more than the {} that can be credited on this invoice.", format_currency(available, &cur))).color(theme::RED));
            }
            form_buttons(ui, form, &mut result, Some((too_much, tax)));
        });
    });
    result
}

fn form_buttons(ui: &mut Ui, form: &mut CreditForm, result: &mut FormResult, ready: Option<(bool, f64)>) {
    if let Some(e) = &form.error {
        ui.add_space(6.0);
        ui.label(RichText::new(e).color(theme::RED));
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let can = matches!(ready, Some((false, _)));
        if ui.add_enabled(can, egui::Button::new(RichText::new("Issue credit note").font(theme::strong(14.0)))).clicked()
            && let Some((_, tax)) = ready
        {
            let items = if form.full {
                Vec::new()
            } else {
                match form.lines.checked() {
                    Ok(l) => l,
                    Err(e) => {
                        form.error = Some(e);
                        return;
                    }
                }
            };
            *result = FormResult::Save(CreditInput {
                invoice_id: form.invoice_id.clone(),
                number: form.number.clone(),
                date: iso(form.date),
                reason: form.reason.clone(),
                full: form.full,
                items,
                tax,
            });
        }
        if ui.button("Cancel").clicked() {
            *result = FormResult::Cancel;
        }
    });
}
