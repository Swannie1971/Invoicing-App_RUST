//! Invoices: the list (search, status filter, balances), create/edit/duplicate with the line
//! editor, view the PDF, email, send a reminder, change the status by hand, and delete.
//! As in the original's Invoices tab.

use std::collections::HashMap;

use chrono::NaiveDate;
use egui::{RichText, TextEdit, Ui};
use egui_extras::Column;
use inv_core::dates::{add_days, format_stored, iso, parse_iso};
use inv_core::invoices::InvoiceStatus;
use inv_core::money::format_currency;
use inv_infra::store::business::{self, BusinessInfo};
use inv_infra::store::clients::{self, Client};
use inv_infra::store::invoices::{self, Invoice, InvoiceBalance, InvoiceInput};
use inv_infra::store::services::{self, Service};

use super::common::{Answer, Confirm, EmailDialog, EmailFor, EmailResult, matches, notice, open_pdf, page_header, search_box};
use super::lines::{LineEditor, totals};
use crate::session::{Notice, Session};
use crate::settings::AppSettings;
use crate::theme::{self, icon};
use crate::widgets;

/// How an invoice's status is shown: the saved status, or "Partially paid" / "Credited".
fn display_status(b: &InvoiceBalance) -> (&'static str, egui::Color32) {
    let partly_paid = b.amount_paid > 0.0 && b.balance_due > 0.0;
    // Settled by credit notes alone, with nothing actually paid
    let credited = b.invoice.status == InvoiceStatus::Paid && b.amount_credited > 0.0 && !(b.amount_paid > 0.0);
    match b.invoice.status {
        _ if credited => ("Credited", theme::VIOLET),
        InvoiceStatus::Overdue => ("Overdue", theme::RED),
        _ if partly_paid => ("Partially paid", theme::AMBER),
        InvoiceStatus::Draft => ("Draft", theme::FAINT),
        InvoiceStatus::Sent => ("Sent", theme::BLUE),
        InvoiceStatus::Paid => ("Paid", theme::accent()),
    }
}

const FILTERS: [&str; 6] = ["All", "Draft", "Sent", "Partially paid", "Overdue", "Paid"];

/// Something the Invoices page asks another page to do.
pub enum Request {
    IssueCreditNote(String),
}

#[derive(Default)]
pub struct InvoicesPage {
    /// Picked up by the app after `show` (e.g. switch to Credit notes).
    pub request: Option<Request>,
    list: Option<Loaded>,
    search: String,
    filter: usize,
    form: Option<InvoiceForm>,
    confirm: Option<Confirm<String>>,
    email: Option<EmailDialog>,
}

#[derive(Clone)]
struct Loaded {
    invoices: Vec<InvoiceBalance>,
    clients: HashMap<String, Client>,
    date_format: String,
}

/// What the form needs besides the invoice itself.
struct FormContext {
    business: BusinessInfo,
    clients: Vec<Client>,
    services: Vec<Service>,
}

struct InvoiceForm {
    id: Option<String>,
    title: String,
    number: String,
    client_id: String,
    date: NaiveDate,
    due: NaiveDate,
    site: String,
    notes: String,
    lines: LineEditor,
    tax: String,
    currency: String,
    ctx: FormContext,
    error: Option<String>,
}

fn context(session: &Session, include_client: Option<&str>) -> Result<FormContext, String> {
    let db = session.db();
    let conn = db.conn();
    let clients = clients::all(conn).map_err(|e| e.to_string())?.into_iter().filter(|c| !c.archived || Some(c.id.as_str()) == include_client).collect();
    Ok(FormContext {
        business: business::get(conn).map_err(|e| e.to_string())?,
        clients,
        services: services::all(conn).map_err(|e| e.to_string())?,
    })
}

impl InvoiceForm {
    fn new(session: &Session) -> Result<Self, String> {
        let ctx = context(session, None)?;
        let today = chrono::Local::now().date_naive();
        let number = inv_infra::store::numbers::peek(session.db().conn(), inv_core::numbering::DocKind::Invoice).map_err(|e| e.to_string())?.0;
        Ok(Self {
            id: None,
            title: "Create invoice".into(),
            number,
            client_id: String::new(),
            date: today,
            due: add_days(today, ctx.business.payment_terms_days),
            site: String::new(),
            notes: ctx.business.default_invoice_notes.clone(),
            lines: LineEditor::new(),
            tax: String::new(),
            currency: ctx.business.currency.clone(),
            ctx,
            error: None,
        })
    }

    fn edit(session: &Session, inv: &Invoice) -> Result<Self, String> {
        let ctx = context(session, Some(&inv.client_id))?;
        let today = chrono::Local::now().date_naive();
        Ok(Self {
            id: Some(inv.id.clone()),
            title: format!("Edit invoice {}", inv.number),
            number: inv.number.clone(),
            client_id: inv.client_id.clone(),
            date: parse_iso(&inv.date).unwrap_or(today),
            due: parse_iso(&inv.due_date).unwrap_or(today),
            site: inv.site.clone(),
            notes: inv.notes.clone(),
            lines: LineEditor::from_lines(&inv.items, &ctx.services),
            tax: super::common::amount_text(inv.tax),
            currency: inv.currency.clone(),
            ctx,
            error: None,
        })
    }

    /// A new invoice prefilled from an existing one: same client, lines, tax and notes, with
    /// the next number, today's date and the same payment terms.
    fn duplicate(session: &Session, inv: &Invoice) -> Result<(Self, Option<String>), String> {
        let mut f = Self::new(session)?;
        f.title = format!("New invoice (copy of {})", inv.number);
        let terms = match (parse_iso(&inv.date), parse_iso(&inv.due_date)) {
            (Some(d), Some(due)) => (due - d).num_days().max(0),
            _ => 0,
        };
        f.due = add_days(f.date, if terms == 0 { 30 } else { terms });
        f.site = inv.site.clone();
        f.notes = inv.notes.clone();
        f.tax = super::common::amount_text(inv.tax);
        f.lines = LineEditor::from_lines(&inv.items, &f.ctx.services);
        // Archived clients aren't offered for new invoices, so the client is left to pick
        let warning = if f.ctx.clients.iter().any(|c| c.id == inv.client_id) {
            f.client_id = inv.client_id.clone();
            None
        } else {
            Some("The original client is archived. Pick a client for the copy.".to_string())
        };
        Ok((f, warning))
    }
}

impl InvoicesPage {
    #[cfg(debug_assertions)]
    pub fn debug_open_form(&mut self, session: &Session) {
        // A copy of the oldest sample invoice, so the form has lines in it
        let first = invoices::all(session.db().conn()).ok().and_then(|l| l.last().cloned());
        self.form = match first {
            Some(inv) => InvoiceForm::duplicate(session, &inv).ok().map(|(f, _)| f),
            None => InvoiceForm::new(session).ok(),
        };
    }

    pub fn refresh(&mut self) {
        self.list = None;
    }

    fn load(session: &Session) -> Result<Loaded, String> {
        let today = chrono::Local::now().date_naive();
        let mut db = session.db();
        // Statuses are brought up to date first, as the original does
        db.write(|tx| invoices::mark_overdue(tx, today)).map_err(|e| e.to_string())?;
        let conn = db.conn();
        Ok(Loaded {
            invoices: invoices::all_with_balances(conn).map_err(|e| e.to_string())?,
            clients: clients::all(conn).map_err(|e| e.to_string())?.into_iter().map(|c| (c.id.clone(), c)).collect(),
            date_format: business::get(conn).map_err(|e| e.to_string())?.date_format,
        })
    }

    pub fn show(&mut self, ui: &mut Ui, session: &Session, settings: &mut AppSettings, notices: &mut Vec<Notice>) {
        if self.list.is_none() {
            match Self::load(session) {
                Ok(l) => self.list = Some(l),
                Err(e) => notices.push(notice(format!("Couldn't read the invoices: {e}"), true)),
            }
        }
        let Some(loaded) = self.list.clone() else { return };

        page_header(ui, "Invoices", |ui| {
            if ui.button(widgets::icon_text(icon::ADD, "Create invoice")).clicked() {
                match InvoiceForm::new(session) {
                    Ok(f) => self.form = Some(f),
                    Err(e) => notices.push(notice(e, true)),
                }
            }
        });
        ui.horizontal(|ui| {
            search_box(ui, &mut self.search, "Search number, client, amount, notes or site...");
            for (i, f) in FILTERS.iter().enumerate() {
                ui.selectable_value(&mut self.filter, i, *f);
            }
        });
        ui.add_space(8.0);

        if loaded.invoices.is_empty() {
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("No invoices yet").font(theme::strong(15.0)));
                ui.label(RichText::new("Create your first invoice.").color(theme::MUTED));
            });
        } else {
            let shown: Vec<&InvoiceBalance> = loaded
                .invoices
                .iter()
                .filter(|b| self.filter == 0 || display_status(b).0 == FILTERS[self.filter])
                .filter(|b| {
                    let c = loaded.clients.get(&b.invoice.client_id);
                    let total = inv_core::money::to_fixed_2(b.invoice.total);
                    matches(&self.search, &[&b.invoice.number, c.map_or("", |c| &c.name), c.map_or("", |c| &c.company), c.map_or("", |c| &c.email), &total, &b.invoice.notes, &b.invoice.site])
                })
                .collect();
            ui.label(RichText::new(format!("{} of {}", shown.len(), loaded.invoices.len())).small().color(theme::FAINT));
            self.table(ui, session, &loaded, &shown, notices);
        }
        self.dialogs(ui, session, settings, notices);
    }

    fn table(&mut self, ui: &mut Ui, session: &Session, loaded: &Loaded, shown: &[&InvoiceBalance], notices: &mut Vec<Notice>) {
        enum Act {
            Status(String, InvoiceStatus),
            Edit(String),
            Remind(String),
            Pdf(String),
            Email(String),
            Copy(String),
            Credit(String),
            Delete(String),
        }
        let mut act = None;
        let fmt = |d: &str| format_stored(d, &loaded.date_format);
        super::common::list_card(ui, |ui| {
            super::common::table(ui)
                .striped(true)
                .column(Column::auto().at_least(90.0))
                .column(Column::remainder().at_least(110.0).clip(true))
                .column(Column::auto().at_least(80.0))
                .column(Column::auto().at_least(80.0))
                .column(Column::auto().at_least(90.0))
                .column(Column::auto().at_least(90.0))
                .column(Column::auto().at_least(115.0))
                .column(Column::exact(215.0))
                .header(26.0, |mut h| {
                    for t in ["INVOICE", "CLIENT", "DATE", "DUE", "TOTAL", "BALANCE DUE", "STATUS", ""] {
                        h.col(|ui| {
                            ui.label(RichText::new(t).font(theme::strong(11.0)).color(theme::FAINT));
                        });
                    }
                })
                .body(|body| {
                    body.heterogeneous_rows(shown.iter().map(|b| {
                        // Taller only for the small lines under the status
                        let extra = [b.amount_paid > 0.0 && b.balance_due > 0.0, b.amount_credited > 0.0, b.invoice.emailed_at.is_some(), b.invoice.reminder_count > 0]
                            .iter()
                            .filter(|x| **x)
                            .count();
                        let site = if b.invoice.site.is_empty() { 0.0 } else { 14.0 };
                        (36.0 + 17.0 * extra as f32).max(36.0 + site)
                    }), |mut row| {
                        let b = shown[row.index()];
                        let inv = &b.invoice;
                        let cur = inv.currency.as_str();
                        let client = loaded.clients.get(&inv.client_id);
                        row.col(|ui| {
                            ui.label(RichText::new(&inv.number).font(theme::strong(13.5)));
                        });
                        row.col(|ui| {
                            super::common::stack(ui, !inv.site.is_empty(), |ui| {
                                ui.label(client.map_or("Unknown", |c| c.name.as_str()));
                                if !inv.site.is_empty() {
                                    ui.add(egui::Label::new(RichText::new(inv.site.lines().next().unwrap_or("")).small().color(theme::MUTED)).truncate());
                                }
                            });
                        });
                        row.col(|ui| {
                            ui.label(fmt(&inv.date));
                        });
                        row.col(|ui| {
                            ui.label(fmt(&inv.due_date));
                        });
                        row.col(|ui| {
                            ui.label(format_currency(inv.total, cur));
                        });
                        row.col(|ui| {
                            if b.balance_due > 0.0 {
                                ui.label(RichText::new(format_currency(b.balance_due, cur)).font(theme::strong(13.5)));
                            } else {
                                ui.label(RichText::new("-").color(theme::FAINT));
                            }
                        });
                        let notes = (b.amount_paid > 0.0 && b.balance_due > 0.0) || b.amount_credited > 0.0 || inv.emailed_at.is_some() || inv.reminder_count > 0;
                        row.col(|ui| {
                            super::common::stack(ui, notes, |ui| {
                                let (label, color) = display_status(b);
                                widgets::pill(ui, label, color);
                                let small = |ui: &mut Ui, t: String| {
                                    ui.label(RichText::new(t).small().color(theme::MUTED));
                                };
                                if b.amount_paid > 0.0 && b.balance_due > 0.0 {
                                    small(ui, format!("Paid {} of {}", format_currency(b.amount_paid, cur), format_currency(inv.total, cur)));
                                }
                                if b.amount_credited > 0.0 {
                                    small(ui, format!("Credited {}", format_currency(b.amount_credited, cur)));
                                }
                                if let Some(e) = &inv.emailed_at {
                                    small(ui, format!("Emailed {}", fmt(e)));
                                }
                                if inv.reminder_count > 0 {
                                    small(ui, format!("Reminded {}× (last {})", inv.reminder_count, inv.last_reminder_at.as_deref().map(fmt).unwrap_or_default()));
                                }
                            });
                        });
                        row.col(|ui| {
                            ui.horizontal(|ui| {
                                let editable = inv.status != InvoiceStatus::Paid && b.amount_credited <= 0.0;
                                if ui.add_enabled(editable, egui::Button::new("Edit").small())
                                    .on_disabled_hover_text("Paid invoices, and invoices with credit notes, can't be edited")
                                    .clicked()
                                {
                                    act = Some(Act::Edit(inv.id.clone()));
                                }
                                if ui.small_button("PDF").on_hover_text("View the PDF").clicked() {
                                    act = Some(Act::Pdf(inv.id.clone()));
                                }
                                if ui.small_button("Email").on_hover_text("Email the invoice").clicked() {
                                    act = Some(Act::Email(inv.id.clone()));
                                }
                                ui.menu_button("⋯", |ui| {
                                    if inv.status == InvoiceStatus::Overdue && ui.button(RichText::new("Send payment reminder").color(theme::AMBER)).clicked() {
                                        act = Some(Act::Remind(inv.id.clone()));
                                        ui.close();
                                    }
                                    ui.menu_button("Change status", |ui| {
                                        for (s, label) in [(InvoiceStatus::Draft, "Draft"), (InvoiceStatus::Sent, "Sent"), (InvoiceStatus::Paid, "Paid"), (InvoiceStatus::Overdue, "Overdue")] {
                                            if ui.add_enabled(s != inv.status, egui::Button::new(label)).clicked() {
                                                act = Some(Act::Status(inv.id.clone(), s));
                                                ui.close();
                                            }
                                        }
                                    });
                                    if ui.button("Duplicate").clicked() {
                                        act = Some(Act::Copy(inv.id.clone()));
                                        ui.close();
                                    }
                                    // Sent, overdue or paid, with something left to credit
                                    let creditable = inv.status != InvoiceStatus::Draft && inv.total - b.amount_credited > 0.004;
                                    if creditable && ui.button("Issue credit note").clicked() {
                                        act = Some(Act::Credit(inv.id.clone()));
                                        ui.close();
                                    }
                                    if ui.button(RichText::new("Delete").color(theme::RED)).clicked() {
                                        act = Some(Act::Delete(inv.id.clone()));
                                        ui.close();
                                    }
                                });
                            });
                        });
                    });
                });
        });

        let get = |id: &str| invoices::get(session.db().conn(), id).ok().flatten();
        match act {
            None => {}
            Some(Act::Status(id, s)) => {
                match session.db().write(|tx| invoices::set_status(tx, &id, s)) {
                    Ok(_) => notices.push(notice("Invoice status updated", false)),
                    Err(e) => notices.push(notice(e.to_string(), true)),
                }
                self.refresh();
            }
            Some(Act::Edit(id)) => match get(&id).ok_or("Invoice not found".to_string()).and_then(|inv| InvoiceForm::edit(session, &inv)) {
                Ok(f) => self.form = Some(f),
                Err(e) => notices.push(notice(e, true)),
            },
            Some(Act::Copy(id)) => match get(&id).ok_or("Invoice not found".to_string()).and_then(|inv| InvoiceForm::duplicate(session, &inv)) {
                Ok((f, warning)) => {
                    if let Some(w) = warning {
                        notices.push(notice(w, true));
                    }
                    self.form = Some(f);
                }
                Err(e) => notices.push(notice(e, true)),
            },
            Some(Act::Pdf(id)) => {
                let pdf = inv_infra::documents::invoice(session.db().conn(), &session.dir, &id);
                if let Err(e) = pdf.map_err(|e| e.to_string()).and_then(|p| open_pdf(&p)) {
                    notices.push(notice(e, true));
                }
            }
            Some(Act::Email(id)) => match EmailDialog::open(session, "Email invoice", EmailFor::Invoice { id }) {
                Ok(d) => self.email = Some(d),
                Err(e) => notices.push(notice(e, true)),
            },
            Some(Act::Remind(id)) => match EmailDialog::open(session, "Send payment reminder", EmailFor::Reminder { id }) {
                Ok(d) => self.email = Some(d),
                Err(e) => notices.push(notice(e, true)),
            },
            Some(Act::Credit(id)) => self.request = Some(Request::IssueCreditNote(id)),
            Some(Act::Delete(id)) => self.confirm = Some(Confirm::new("Delete invoice", "Are you sure you want to delete this invoice?", "Delete", true, id)),
        }
    }

    fn dialogs(&mut self, ui: &mut Ui, session: &Session, settings: &mut AppSettings, notices: &mut Vec<Notice>) {
        if let Some(form) = &mut self.form {
            let mut show_costs = settings.show_costs;
            let result = invoice_form(ui, form, &mut show_costs);
            if show_costs != settings.show_costs {
                settings.show_costs = show_costs;
                let _ = settings.save(&session.dir);
            }
            match result {
                FormResult::Open => {}
                FormResult::Cancel => self.form = None,
                FormResult::Save(input) => {
                    let today = chrono::Local::now().date_naive();
                    let id = form.id.clone();
                    let saved = session.db().write(|tx| match &id {
                        Some(id) => invoices::update(tx, id, &input, today),
                        None => invoices::create(tx, &input, today),
                    });
                    match saved {
                        Ok(inv) => {
                            notices.push(notice(if id.is_some() { format!("Invoice {} updated", inv.number) } else { format!("Invoice {} created", inv.number) }, false));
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
                    match session.db().write(|tx| invoices::delete(tx, &id)) {
                        Ok(()) => notices.push(notice("Invoice deleted", false)),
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
    Save(InvoiceInput),
}

fn invoice_form(ui: &mut Ui, form: &mut InvoiceForm, show_costs: &mut bool) -> FormResult {
    let mut result = FormResult::Open;
    let max_height = ui.ctx().content_rect().height() * 0.85;
    let modal = egui::Modal::new(egui::Id::unique("invoice-form")).show(ui.ctx(), |ui| {
        ui.set_width(1040.0);
        ui.label(RichText::new(&form.title).font(theme::strong(18.0)));
        ui.add_space(10.0);
        egui::ScrollArea::vertical().max_height(max_height).min_scrolled_height(max_height.min(640.0)).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("invoice-head").num_columns(4).spacing([12.0, 9.0]).show(ui, |ui| {
                ui.label("Client *");
                let name = form.ctx.clients.iter().find(|c| c.id == form.client_id).map(|c| c.name.clone()).unwrap_or_else(|| "Choose a client".into());
                egui::ComboBox::from_id_salt("inv-client").width(300.0).selected_text(name).show_ui(ui, |ui| {
                    for c in &form.ctx.clients {
                        let label = if c.company.is_empty() { c.name.clone() } else { format!("{} ({})", c.name, c.company) };
                        ui.selectable_value(&mut form.client_id, c.id.clone(), label);
                    }
                });
                ui.label("Invoice number");
                ui.add_enabled(form.id.is_none(), TextEdit::singleline(&mut form.number).desired_width(150.0))
                    .on_hover_text("The next number in your sequence. You can type another one; numbers already used are refused.");
                ui.end_row();
                ui.label("Date *");
                super::common::date_picker(ui, &mut form.date, "inv-date", &form.ctx.business.date_format);
                ui.label("Due date *");
                super::common::date_picker(ui, &mut form.due, "inv-due", &form.ctx.business.date_format);
                ui.end_row();
            });
            ui.add_space(8.0);
            ui.label("Job / site (optional: job name and/or address)");
            ui.add(TextEdit::multiline(&mut form.site).desired_width(f32::INFINITY).desired_rows(2).char_limit(500).hint_text("e.g. Warehouse cameras, 1200 Industrial Blvd, Austin TX"));
            ui.add_space(10.0);

            form.lines.show(ui, "invoice", &form.ctx.services, &form.currency, show_costs);
            ui.add_space(12.0);

            let b = &form.ctx.business;
            let mut tax = 0.0;
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(560.0);
                    ui.label("Notes");
                    ui.add(TextEdit::multiline(&mut form.notes).desired_width(540.0).desired_rows(5));
                });
                ui.vertical(|ui| {
                    tax = totals(ui, &form.lines.lines(), &mut form.tax, b.tax_enabled, b.tax_rate, &b.tax_name, &form.currency, *show_costs);
                });
            });

            if let Some(e) = &form.error {
                ui.add_space(6.0);
                ui.label(RichText::new(e).color(theme::RED));
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let save = if form.id.is_some() { "Save changes" } else { "Create invoice" };
                if ui.button(RichText::new(save).font(theme::strong(14.0))).clicked() {
                    if form.client_id.is_empty() {
                        form.error = Some("Choose a client".into());
                    } else {
                        match form.lines.checked() {
                            Ok(items) => {
                                result = FormResult::Save(InvoiceInput {
                                    client_id: form.client_id.clone(),
                                    number: form.number.clone(),
                                    date: iso(form.date),
                                    due_date: iso(form.due),
                                    items,
                                    tax,
                                    notes: form.notes.clone(),
                                    site: form.site.clone(),
                                });
                            }
                            Err(e) => form.error = Some(e),
                        }
                    }
                }
                if ui.button("Cancel").clicked() {
                    result = FormResult::Cancel;
                }
            });
        });
    });
    // A click outside doesn't close this form (a half-typed invoice would be lost); Cancel does
    let _ = modal;
    result
}
