//! Quotes: the list, create/edit/duplicate with the line editor, PDF, email, status, delete,
//! and turning a quote into an invoice (in full, as a deposit invoice, or the final invoice
//! after a deposit). As in the original's Quotes tab.

use std::collections::HashMap;

use chrono::NaiveDate;
use egui::{RichText, TextEdit, Ui};
use egui_extras::Column;
use inv_core::dates::{add_days, format_stored, iso, parse_iso};
use inv_core::money::{format_currency, round_cents};
use inv_core::numbering::DocKind;
use inv_core::quotes::{DepositRequest, QuoteStatus};
use inv_infra::store::business::{self, BusinessInfo};
use inv_infra::store::clients::{self, Client};
use inv_infra::store::invoices::{self, Invoice};
use inv_infra::store::quotes::{self, Convert, Quote, QuoteInput};
use inv_infra::store::services::{self, Service};

use super::common::{Answer, Confirm, EmailDialog, EmailFor, EmailResult, date_picker, matches, notice, open_pdf, page_header, parse_amount, search_box};
use super::lines::{LineEditor, totals};
use crate::session::{Notice, Session};
use crate::settings::AppSettings;
use crate::theme::{self, icon};
use crate::widgets;

fn status_label(s: QuoteStatus) -> (&'static str, egui::Color32) {
    match s {
        QuoteStatus::Draft => ("Draft", theme::FAINT),
        QuoteStatus::Sent => ("Sent", theme::BLUE),
        QuoteStatus::Accepted => ("Accepted", theme::accent()),
        QuoteStatus::Declined => ("Declined", theme::RED),
        QuoteStatus::Expired => ("Expired", theme::AMBER),
        QuoteStatus::Converted => ("Converted", theme::VIOLET),
    }
}

#[derive(Default)]
pub struct QuotesPage {
    list: Option<Loaded>,
    search: String,
    form: Option<QuoteForm>,
    convert: Option<ConvertDialog>,
    confirm: Option<Confirm<String>>,
    email: Option<EmailDialog>,
}

#[derive(Clone)]
struct Loaded {
    quotes: Vec<Quote>,
    clients: HashMap<String, Client>,
    invoices: HashMap<String, Invoice>,
    date_format: String,
}

struct FormContext {
    business: BusinessInfo,
    clients: Vec<Client>,
    services: Vec<Service>,
}

struct QuoteForm {
    id: Option<String>,
    title: String,
    number: String,
    client_id: String,
    date: NaiveDate,
    valid_until: NaiveDate,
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
    Ok(FormContext {
        business: business::get(conn).map_err(|e| e.to_string())?,
        clients: clients::all(conn).map_err(|e| e.to_string())?.into_iter().filter(|c| !c.archived || Some(c.id.as_str()) == include_client).collect(),
        services: services::all(conn).map_err(|e| e.to_string())?,
    })
}

impl QuoteForm {
    fn new(session: &Session) -> Result<Self, String> {
        let ctx = context(session, None)?;
        let today = chrono::Local::now().date_naive();
        let number = inv_infra::store::numbers::peek(session.db().conn(), DocKind::Quote).map_err(|e| e.to_string())?.0;
        Ok(Self {
            id: None,
            title: "Create quote".into(),
            number,
            client_id: String::new(),
            date: today,
            valid_until: add_days(today, ctx.business.quote_valid_days),
            site: String::new(),
            notes: ctx.business.default_quote_notes.clone(),
            lines: LineEditor::new(),
            tax: String::new(),
            currency: ctx.business.currency.clone(),
            ctx,
            error: None,
        })
    }

    fn edit(session: &Session, q: &Quote) -> Result<Self, String> {
        let ctx = context(session, Some(&q.client_id))?;
        let today = chrono::Local::now().date_naive();
        Ok(Self {
            id: Some(q.id.clone()),
            title: format!("Edit quote {}", q.number),
            number: q.number.clone(),
            client_id: q.client_id.clone(),
            date: parse_iso(&q.date).unwrap_or(today),
            valid_until: parse_iso(&q.valid_until).unwrap_or(today),
            site: q.site.clone(),
            notes: q.notes.clone(),
            lines: LineEditor::from_lines(&q.items, &ctx.services),
            tax: super::common::amount_text(q.tax),
            currency: q.currency.clone(),
            ctx,
            error: None,
        })
    }

    /// A new quote prefilled from an existing one, with the next number and today's date.
    fn duplicate(session: &Session, q: &Quote) -> Result<(Self, Option<String>), String> {
        let mut f = Self::new(session)?;
        f.title = format!("New quote (copy of {})", q.number);
        f.site = q.site.clone();
        f.notes = q.notes.clone();
        f.tax = super::common::amount_text(q.tax);
        f.lines = LineEditor::from_lines(&q.items, &f.ctx.services);
        let warning = if f.ctx.clients.iter().any(|c| c.id == q.client_id) {
            f.client_id = q.client_id.clone();
            None
        } else {
            Some("The original client is archived. Pick a client for the copy.".to_string())
        };
        Ok((f, warning))
    }
}

/// "Convert to invoice": in full, as a deposit, or the final invoice after a deposit.
struct ConvertDialog {
    quote: Quote,
    deposit: Option<Invoice>,
    as_deposit: bool,
    value: String,
    by_percent: bool,
    terms_days: i64,
}

impl QuotesPage {
    #[cfg(debug_assertions)]
    pub fn debug_open_form(&mut self, session: &Session) {
        self.form = QuoteForm::new(session).ok();
    }

    /// The Convert dialog for the first draft quote, as a deposit (for DN_SHOT).
    #[cfg(debug_assertions)]
    pub fn debug_open_convert(&mut self, session: &Session) {
        let db = session.db();
        let Some(q) = quotes::all(db.conn()).ok().and_then(|l| l.into_iter().find(|q| q.deposit_invoice_id.is_none() && q.converted_invoice_id.is_none())) else { return };
        self.convert = Some(ConvertDialog { quote: q, deposit: None, as_deposit: true, value: "50".into(), by_percent: true, terms_days: 30 });
    }

    pub fn refresh(&mut self) {
        self.list = None;
    }

    fn load(session: &Session) -> inv_infra::store::Result<Loaded> {
        let db = session.db();
        let conn = db.conn();
        Ok(Loaded {
            quotes: quotes::all(conn)?,
            clients: clients::all(conn)?.into_iter().map(|c| (c.id.clone(), c)).collect(),
            invoices: invoices::all(conn)?.into_iter().map(|i| (i.id.clone(), i)).collect(),
            date_format: business::get(conn)?.date_format,
        })
    }

    pub fn show(&mut self, ui: &mut Ui, session: &Session, settings: &mut AppSettings, notices: &mut Vec<Notice>) {
        if self.list.is_none() {
            match Self::load(session) {
                Ok(l) => self.list = Some(l),
                Err(e) => notices.push(notice(format!("Couldn't read the quotes: {e}"), true)),
            }
        }
        let Some(loaded) = self.list.clone() else { return };

        page_header(ui, "Quotes", |ui| {
            if ui.button(widgets::icon_text(icon::ADD, "Create quote")).clicked() {
                match QuoteForm::new(session) {
                    Ok(f) => self.form = Some(f),
                    Err(e) => notices.push(notice(e, true)),
                }
            }
        });
        search_box(ui, &mut self.search, "Search number, client, amount, notes or site...");
        ui.add_space(8.0);

        if loaded.quotes.is_empty() {
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("No quotes yet").font(theme::strong(15.0)));
                ui.label(RichText::new("Create your first quotation.").color(theme::MUTED));
            });
        } else {
            let shown: Vec<&Quote> = loaded
                .quotes
                .iter()
                .filter(|q| {
                    let c = loaded.clients.get(&q.client_id);
                    let total = inv_core::money::to_fixed_2(q.total);
                    let converted = q.converted_invoice_id.as_ref().and_then(|id| loaded.invoices.get(id)).map_or("", |i| i.number.as_str());
                    matches(&self.search, &[&q.number, c.map_or("", |c| &c.name), c.map_or("", |c| &c.company), c.map_or("", |c| &c.email), &total, &q.notes, converted, &q.site])
                })
                .collect();
            ui.label(RichText::new(format!("{} of {}", shown.len(), loaded.quotes.len())).small().color(theme::FAINT));
            self.table(ui, session, &loaded, &shown, notices);
        }
        self.dialogs(ui, session, settings, notices);
    }

    fn table(&mut self, ui: &mut Ui, session: &Session, loaded: &Loaded, shown: &[&Quote], notices: &mut Vec<Notice>) {
        enum Act {
            Status(String, QuoteStatus),
            Convert(String),
            Edit(String),
            Pdf(String),
            Email(String),
            Copy(String),
            Delete(String),
        }
        let mut act = None;
        let today = iso(chrono::Local::now().date_naive());
        let fmt = |d: &str| format_stored(d, &loaded.date_format);
        super::common::list_card(ui, |ui| {
            super::common::table(ui)
                .striped(true)
                .column(Column::auto().at_least(90.0))
                .column(Column::remainder().at_least(110.0).clip(true))
                .column(Column::auto().at_least(80.0))
                .column(Column::auto().at_least(85.0))
                .column(Column::auto().at_least(90.0))
                .column(Column::auto().at_least(120.0))
                .column(Column::exact(290.0))
                .header(26.0, |mut h| {
                    for t in ["QUOTE", "CLIENT", "DATE", "VALID UNTIL", "TOTAL", "STATUS", ""] {
                        h.col(|ui| {
                            ui.label(RichText::new(t).font(theme::strong(11.0)).color(theme::FAINT));
                        });
                    }
                })
                .body(|body| {
                    body.heterogeneous_rows(shown.iter().map(|q| if q.deposit_invoice_id.is_some() || !q.site.is_empty() { 52.0 } else { 36.0 }), |mut row| {
                        let q = shown[row.index()];
                        let client = loaded.clients.get(&q.client_id);
                        let deposit = q.deposit_invoice_id.as_ref().and_then(|id| loaded.invoices.get(id));
                        let converted_to = q.converted_invoice_id.as_ref().and_then(|id| loaded.invoices.get(id));
                        let is_converted = q.status == QuoteStatus::Converted;
                        row.col(|ui| {
                            ui.label(RichText::new(&q.number).font(theme::strong(13.5)));
                        });
                        row.col(|ui| {
                            super::common::stack(ui, !q.site.is_empty(), |ui| {
                                ui.label(client.map_or("Unknown", |c| c.name.as_str()));
                                if !q.site.is_empty() {
                                    ui.label(RichText::new(q.site.lines().next().unwrap_or("")).small().color(theme::MUTED));
                                }
                            });
                        });
                        row.col(|ui| {
                            ui.label(fmt(&q.date));
                        });
                        row.col(|ui| {
                            // Still open but past its valid-until date: shown in red
                            let open = matches!(q.status, QuoteStatus::Draft | QuoteStatus::Sent);
                            let text = RichText::new(fmt(&q.valid_until));
                            if open && q.valid_until.as_str() < today.as_str() {
                                ui.label(text.color(theme::RED)).on_hover_text("Past its valid-until date");
                            } else {
                                ui.label(text);
                            }
                        });
                        row.col(|ui| {
                            ui.label(format_currency(q.total, &q.currency));
                        });
                        row.col(|ui| {
                            super::common::stack(ui, deposit.is_some(), |ui| {
                                let (label, color) = status_label(q.status);
                                match converted_to {
                                    Some(inv) if is_converted => widgets::pill(ui, &format!("Converted → {}", inv.number), color),
                                    _ => widgets::pill(ui, label, color),
                                };
                                if let Some(d) = deposit {
                                    ui.add(egui::Label::new(RichText::new(format!("Deposit {}", d.number)).small().color(theme::MUTED)).extend()).on_hover_text(format!("Deposit invoice {} for {}", d.number, format_currency(d.total, &q.currency)));
                                }
                            });
                        });
                        row.col(|ui| {
                            ui.horizontal(|ui| {
                                if !is_converted && q.status != QuoteStatus::Declined {
                                    let label = if deposit.is_some() { "Final invoice" } else { "Convert" };
                                    let hover = if deposit.is_some() { "Final invoice for the rest" } else { "Convert to invoice" };
                                    if ui.small_button(RichText::new(label).color(theme::accent())).on_hover_text(hover).clicked() {
                                        act = Some(Act::Convert(q.id.clone()));
                                    }
                                }
                                if !is_converted && deposit.is_none() && ui.small_button("Edit").clicked() {
                                    act = Some(Act::Edit(q.id.clone()));
                                }
                                if ui.small_button("PDF").clicked() {
                                    act = Some(Act::Pdf(q.id.clone()));
                                }
                                if ui.small_button("Email").clicked() {
                                    act = Some(Act::Email(q.id.clone()));
                                }
                                ui.menu_button("⋯", |ui| {
                                    if !is_converted {
                                        ui.menu_button("Change status", |ui| {
                                            for s in QuoteStatus::CHOOSABLE {
                                                if ui.add_enabled(s != q.status, egui::Button::new(status_label(s).0)).clicked() {
                                                    act = Some(Act::Status(q.id.clone(), s));
                                                    ui.close();
                                                }
                                            }
                                        });
                                    }
                                    if ui.button("Duplicate").clicked() {
                                        act = Some(Act::Copy(q.id.clone()));
                                        ui.close();
                                    }
                                    if ui.button(RichText::new("Delete").color(theme::RED)).clicked() {
                                        act = Some(Act::Delete(q.id.clone()));
                                        ui.close();
                                    }
                                });
                            });
                        });
                    });
                });
        });

        let get = |id: &str| quotes::get(session.db().conn(), id).ok().flatten();
        match act {
            None => {}
            Some(Act::Status(id, s)) => {
                match session.db().write(|tx| quotes::set_status(tx, &id, s)) {
                    Ok(_) => notices.push(notice("Quote status updated", false)),
                    Err(e) => notices.push(notice(e.to_string(), true)),
                }
                self.refresh();
            }
            Some(Act::Convert(id)) => match get(&id) {
                Some(q) => {
                    let db = session.db();
                    let deposit = quotes::deposit_invoice(db.conn(), &q).ok().flatten();
                    let terms_days = business::get(db.conn()).map(|b| b.payment_terms_days).unwrap_or(30);
                    self.convert = Some(ConvertDialog { quote: q, deposit, as_deposit: false, value: String::new(), by_percent: true, terms_days });
                }
                None => notices.push(notice("Quote not found", true)),
            },
            Some(Act::Edit(id)) => match get(&id).ok_or("Quote not found".to_string()).and_then(|q| QuoteForm::edit(session, &q)) {
                Ok(f) => self.form = Some(f),
                Err(e) => notices.push(notice(e, true)),
            },
            Some(Act::Copy(id)) => match get(&id).ok_or("Quote not found".to_string()).and_then(|q| QuoteForm::duplicate(session, &q)) {
                Ok((f, warning)) => {
                    if let Some(w) = warning {
                        notices.push(notice(w, true));
                    }
                    self.form = Some(f);
                }
                Err(e) => notices.push(notice(e, true)),
            },
            Some(Act::Pdf(id)) => {
                let pdf = inv_infra::documents::quote(session.db().conn(), &session.dir, &id);
                if let Err(e) = pdf.map_err(|e| e.to_string()).and_then(|p| open_pdf(&p)) {
                    notices.push(notice(e, true));
                }
            }
            Some(Act::Email(id)) => match EmailDialog::open(session, "Email quote", EmailFor::Quote { id }) {
                Ok(d) => self.email = Some(d),
                Err(e) => notices.push(notice(e, true)),
            },
            Some(Act::Delete(id)) => self.confirm = Some(Confirm::new("Delete quote", "Are you sure you want to delete this quote?", "Delete", true, id)),
        }
    }

    fn dialogs(&mut self, ui: &mut Ui, session: &Session, settings: &mut AppSettings, notices: &mut Vec<Notice>) {
        if let Some(form) = &mut self.form {
            let mut show_costs = settings.show_costs;
            let result = quote_form(ui, form, &mut show_costs);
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
                        Some(id) => quotes::update(tx, id, &input),
                        None => quotes::create(tx, &input, today),
                    });
                    match saved {
                        Ok(q) => {
                            notices.push(notice(if id.is_some() { format!("Quote {} updated", q.number) } else { format!("Quote {} created", q.number) }, false));
                            self.form = None;
                            self.refresh();
                        }
                        Err(e) => form.error = Some(e.to_string()),
                    }
                }
            }
        }
        if let Some(dialog) = &mut self.convert {
            match convert_dialog(ui, dialog) {
                ConvertResult::Open => {}
                ConvertResult::Cancel => self.convert = None,
                ConvertResult::Go(how) => {
                    let today = chrono::Local::now().date_naive();
                    let id = dialog.quote.id.clone();
                    let number = dialog.quote.number.clone();
                    match session.db().write(|tx| quotes::convert(tx, &id, how, today)) {
                        Ok(c) => {
                            let what = if c.deposit { "Deposit invoice" } else if c.is_final { "Final invoice" } else { "Invoice" };
                            notices.push(notice(format!("{what} {} created from quote {number}", c.invoice_number), false));
                            self.convert = None;
                            self.refresh();
                        }
                        Err(e) => notices.push(notice(e.to_string(), true)),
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
                    match session.db().write(|tx| quotes::delete(tx, &id)) {
                        Ok(()) => notices.push(notice("Quote deleted", false)),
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

enum ConvertResult {
    Open,
    Cancel,
    Go(Convert),
}

fn convert_dialog(ui: &mut Ui, d: &mut ConvertDialog) -> ConvertResult {
    let mut result = ConvertResult::Open;
    let q = &d.quote;
    let cur = q.currency.clone();
    let modal = egui::Modal::new(egui::Id::unique("convert-quote")).show(ui.ctx(), |ui| {
        ui.set_width(560.0);
        let title = if d.deposit.is_some() { format!("Final invoice for {}", q.number) } else { format!("Convert {} to invoice", q.number) };
        ui.label(RichText::new(title).font(theme::strong(18.0)));
        ui.add_space(6.0);
        ui.label(RichText::new(format!("Quote total: {}", format_currency(q.total, &cur))).color(theme::MUTED));
        ui.add_space(10.0);

        let mut valid = true;
        let mut how = Convert::Full;
        match &d.deposit {
            Some(dep) => {
                ui.label(format!("Deposit already invoiced on {}: {}.", dep.number, format_currency(dep.total, &cur)));
                ui.label(format!("The final invoice lists the whole job, less the deposit: {}.", format_currency(round_cents(q.total - dep.total), &cur)));
            }
            None => {
                ui.radio_value(&mut d.as_deposit, false, RichText::new(format!("Full invoice: all the quote's lines, {}", format_currency(q.total, &cur))).font(theme::strong(13.5)));
                ui.radio_value(&mut d.as_deposit, true, RichText::new("Deposit invoice: part of the total now, the rest later").font(theme::strong(13.5)));
                if d.as_deposit {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label("Deposit");
                        ui.add(TextEdit::singleline(&mut d.value).desired_width(90.0).hint_text(if d.by_percent { "50" } else { "0.00" }));
                        egui::ComboBox::from_id_salt("deposit-unit").width(90.0).selected_text(if d.by_percent { "%" } else { "amount" }).show_ui(ui, |ui| {
                            ui.selectable_value(&mut d.by_percent, true, "%");
                            ui.selectable_value(&mut d.by_percent, false, "amount");
                        });
                    });
                    let value = parse_amount(&d.value).unwrap_or(0.0);
                    let amount = round_cents(if d.by_percent { q.total * value / 100.0 } else { value });
                    valid = amount > 0.0 && amount < q.total;
                    if valid {
                        ui.label(format!("Deposit invoice total: {}", format_currency(amount, &cur)));
                        ui.label(RichText::new(format!("Then {} on the final invoice", format_currency(q.total - amount, &cur))).color(theme::MUTED));
                    } else {
                        ui.label(RichText::new("Must be more than 0 and less than the quote total").color(theme::RED));
                    }
                    how = Convert::Deposit(if d.by_percent { DepositRequest::Percent(value) } else { DepositRequest::Amount(value) });
                }
            }
        }
        ui.add_space(10.0);
        let due = if d.terms_days == 0 { "due the same day (COD)".to_string() } else { format!("due in {} days", d.terms_days) };
        ui.label(RichText::new(format!("The invoice is created as a draft, dated today and {due}. You can edit it before sending.")).small().color(theme::MUTED));
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let label = if d.deposit.is_some() { "Create final invoice" } else if d.as_deposit { "Create deposit invoice" } else { "Create invoice" };
            if ui.add_enabled(valid, egui::Button::new(RichText::new(label).font(theme::strong(14.0)))).clicked() {
                result = ConvertResult::Go(how);
            }
            if ui.button("Cancel").clicked() {
                result = ConvertResult::Cancel;
            }
        });
    });
    if modal.should_close() && matches!(result, ConvertResult::Open) {
        result = ConvertResult::Cancel;
    }
    result
}

enum FormResult {
    Open,
    Cancel,
    Save(QuoteInput),
}

fn quote_form(ui: &mut Ui, form: &mut QuoteForm, show_costs: &mut bool) -> FormResult {
    let mut result = FormResult::Open;
    let max_height = ui.ctx().content_rect().height() * 0.85;
    // A click outside doesn't close this form (a half-typed quote would be lost); Cancel does
    egui::Modal::new(egui::Id::unique("quote-form")).show(ui.ctx(), |ui| {
        ui.set_width(1040.0);
        ui.label(RichText::new(&form.title).font(theme::strong(18.0)));
        ui.add_space(10.0);
        egui::ScrollArea::vertical().max_height(max_height).min_scrolled_height(max_height.min(640.0)).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("quote-head").num_columns(4).spacing([12.0, 9.0]).show(ui, |ui| {
                ui.label("Client *");
                let name = form.ctx.clients.iter().find(|c| c.id == form.client_id).map(|c| c.name.clone()).unwrap_or_else(|| "Choose a client".into());
                egui::ComboBox::from_id_salt("quote-client").width(300.0).selected_text(name).show_ui(ui, |ui| {
                    for c in &form.ctx.clients {
                        let label = if c.company.is_empty() { c.name.clone() } else { format!("{} ({})", c.name, c.company) };
                        ui.selectable_value(&mut form.client_id, c.id.clone(), label);
                    }
                });
                ui.label("Quote number");
                ui.add_enabled(form.id.is_none(), TextEdit::singleline(&mut form.number).desired_width(150.0));
                ui.end_row();
                let fmt = form.ctx.business.date_format.clone();
                ui.label("Date *");
                date_picker(ui, &mut form.date, "quote-date", &fmt);
                ui.label("Valid until *");
                date_picker(ui, &mut form.valid_until, "quote-valid", &fmt);
                ui.end_row();
            });
            ui.add_space(8.0);
            ui.label("Job / site (optional: job name and/or address)");
            ui.add(TextEdit::multiline(&mut form.site).desired_width(f32::INFINITY).desired_rows(2).char_limit(500));
            ui.add_space(10.0);
            form.lines.show(ui, "quote", &form.ctx.services, &form.currency, show_costs);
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
                let save = if form.id.is_some() { "Save changes" } else { "Create quote" };
                if ui.button(RichText::new(save).font(theme::strong(14.0))).clicked() {
                    if form.client_id.is_empty() {
                        form.error = Some("Choose a client".into());
                    } else {
                        match form.lines.checked() {
                            Ok(items) => {
                                result = FormResult::Save(QuoteInput {
                                    client_id: form.client_id.clone(),
                                    number: form.number.clone(),
                                    date: iso(form.date),
                                    valid_until: iso(form.valid_until),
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
    result
}
