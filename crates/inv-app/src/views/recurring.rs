//! Recurring invoices: schedules that make an invoice every day/week/month/quarter/year.
//! The list (pause/resume, generate now, history), the form with a preview of the next dates,
//! and "Check due now". As in the original's Recurring tab.

use chrono::NaiveDate;
use egui::{RichText, TextEdit, Ui};
use egui_extras::{Column, TableBuilder};
use inv_core::dates::{format_date, format_stored, iso, parse_iso};
use inv_core::money::format_currency;
use inv_core::recurring::{Frequency, next_date};
use inv_infra::store::business::{self, BusinessInfo};
use inv_infra::store::clients::{self, Client};
use inv_infra::store::invoices::Invoice;
use inv_infra::store::recurring::{self, Recurring, RecurringInput};
use inv_infra::store::services::{self, Service};

use super::common::{Answer, Confirm, date_picker, notice, page_header};
use super::lines::{LineEditor, totals};
use crate::session::{Notice, Session};
use crate::settings::AppSettings;
use crate::theme::{self, icon};
use crate::widgets;

fn frequency_label(f: Frequency) -> &'static str {
    match f {
        Frequency::Daily => "Daily",
        Frequency::Weekly => "Weekly",
        Frequency::Monthly => "Monthly",
        Frequency::Quarterly => "Quarterly",
        Frequency::Yearly => "Yearly",
    }
}

/// "Monthly", or "Every 2 weeks" (the original showed "Every 2 weekly").
fn how_often(f: Option<Frequency>, n: i64) -> String {
    let Some(f) = f else { return "?".into() };
    if n <= 1 {
        return frequency_label(f).into();
    }
    let unit = match f {
        Frequency::Daily => "days",
        Frequency::Weekly => "weeks",
        Frequency::Monthly => "months",
        Frequency::Quarterly => "quarters",
        Frequency::Yearly => "years",
    };
    format!("Every {n} {unit}")
}

#[derive(Default)]
pub struct RecurringPage {
    list: Option<(Vec<Recurring>, String, String)>,
    form: Option<RecurringForm>,
    confirm: Option<Confirm<Act>>,
    /// (client name, invoices made)
    history: Option<(String, Vec<Invoice>)>,
}

#[derive(Clone)]
enum Act {
    Delete(String),
    GenerateNow(String),
}

struct RecurringForm {
    id: Option<String>,
    client_id: String,
    frequency: Frequency,
    interval: i64,
    start: NaiveDate,
    has_end: bool,
    end: NaiveDate,
    due_days: i64,
    auto_send: bool,
    site: String,
    notes: String,
    lines: LineEditor,
    tax: String,
    business: BusinessInfo,
    clients: Vec<Client>,
    services: Vec<Service>,
    error: Option<String>,
}

impl RecurringForm {
    fn new(session: &Session, existing: Option<&Recurring>) -> Result<Self, String> {
        let db = session.db();
        let conn = db.conn();
        let business = business::get(conn).map_err(|e| e.to_string())?;
        let keep = existing.map(|r| r.client_id.as_str());
        let clients: Vec<Client> = clients::all(conn).map_err(|e| e.to_string())?.into_iter().filter(|c| !c.archived || Some(c.id.as_str()) == keep).collect();
        let services = services::all(conn).map_err(|e| e.to_string())?;
        let today = chrono::Local::now().date_naive();
        Ok(match existing {
            None => Self {
                id: None,
                client_id: String::new(),
                frequency: Frequency::Monthly,
                interval: 1,
                start: today,
                has_end: false,
                end: today,
                due_days: business.payment_terms_days,
                auto_send: false,
                site: String::new(),
                notes: business.default_invoice_notes.clone(),
                lines: LineEditor::new(),
                tax: String::new(),
                business,
                clients,
                services,
                error: None,
            },
            Some(r) => Self {
                id: Some(r.id.clone()),
                client_id: r.client_id.clone(),
                frequency: r.frequency.unwrap_or(Frequency::Monthly),
                interval: r.interval_count.max(1),
                start: parse_iso(&r.start_date).unwrap_or(today),
                has_end: r.end_date.is_some(),
                end: r.end_date.as_deref().and_then(parse_iso).unwrap_or(today),
                due_days: r.due_days,
                auto_send: r.auto_send,
                site: r.site.clone(),
                notes: r.notes.clone(),
                lines: LineEditor::from_lines(&r.items, &services),
                tax: super::common::amount_text(r.tax),
                business,
                clients,
                services,
                error: None,
            },
        })
    }

    /// The first five invoice dates from the start date (stopping at the end date).
    fn preview(&self) -> Vec<NaiveDate> {
        let mut dates = Vec::new();
        let mut d = self.start;
        while dates.len() < 5 && !(self.has_end && d > self.end) {
            dates.push(d);
            let n = next_date(d, Some(self.frequency), self.interval.max(1));
            if n == d {
                break;
            }
            d = n;
        }
        dates
    }
}

impl RecurringPage {
    #[cfg(debug_assertions)]
    pub fn debug_open_form(&mut self, session: &Session) {
        self.form = RecurringForm::new(session, None).ok();
    }

    pub fn refresh(&mut self) {
        self.list = None;
    }

    pub fn show(&mut self, ui: &mut Ui, session: &Session, settings: &mut AppSettings, notices: &mut Vec<Notice>) {
        if self.list.is_none() {
            let db = session.db();
            let loaded = recurring::all(db.conn()).and_then(|l| {
                let b = business::get(db.conn())?;
                Ok((l, b.date_format, b.currency))
            });
            match loaded {
                Ok(v) => self.list = Some(v),
                Err(e) => notices.push(notice(format!("Couldn't read the recurring invoices: {e}"), true)),
            }
        }
        let (all, date_format, currency) = self.list.clone().unwrap_or_default();

        page_header(ui, "Recurring invoices", |ui| {
            if ui.button(widgets::icon_text(icon::ADD, "Create recurring invoice")).clicked() {
                match RecurringForm::new(session, None) {
                    Ok(f) => self.form = Some(f),
                    Err(e) => notices.push(notice(e, true)),
                }
            }
            if ui.button("Check due now").on_hover_text("Make the invoices that are due today (this also happens automatically once a day)").clicked() {
                self.check_due(session, notices);
            }
        });

        if all.is_empty() {
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("No recurring invoices yet").font(theme::strong(15.0)));
                ui.label(RichText::new("Create a schedule for work you bill regularly, e.g. a monthly maintenance fee.").color(theme::MUTED));
            });
        } else {
            enum Do {
                History(String, String),
                Toggle(String),
                Edit(Recurring),
                Now(String),
                Delete(String),
            }
            let mut act = None;
            theme::card_frame().show(ui, |ui| {
                TableBuilder::new(ui)
                    .striped(true)
                    .column(Column::remainder().at_least(140.0).clip(true))
                    .column(Column::auto().at_least(130.0))
                    .column(Column::auto().at_least(100.0))
                    .column(Column::auto().at_least(90.0))
                    .column(Column::auto().at_least(80.0))
                    .column(Column::exact(290.0))
                    .header(26.0, |mut h| {
                        for t in ["CLIENT", "FREQUENCY", "NEXT INVOICE", "TOTAL", "STATUS", ""] {
                            h.col(|ui| {
                                ui.label(RichText::new(t).font(theme::strong(11.0)).color(theme::FAINT));
                            });
                        }
                    })
                    .body(|body| {
                        body.rows(36.0, all.len(), |mut row| {
                            let r = &all[row.index()];
                            row.col(|ui| {
                                ui.label(&r.client_name);
                            });
                            row.col(|ui| {
                                ui.label(how_often(r.frequency, r.interval_count));
                            });
                            row.col(|ui| {
                                ui.label(format_stored(&r.next_invoice_date, &date_format));
                            });
                            row.col(|ui| {
                                ui.label(format_currency(r.total, &currency));
                            });
                            row.col(|ui| {
                                if r.is_active {
                                    widgets::pill(ui, "Active", theme::GREEN);
                                } else {
                                    widgets::pill(ui, "Paused", theme::FAINT);
                                }
                            });
                            row.col(|ui| {
                                ui.horizontal(|ui| {
                                    if ui.small_button("Generate now").clicked() {
                                        act = Some(Do::Now(r.id.clone()));
                                    }
                                    if ui.small_button(if r.is_active { "Pause" } else { "Resume" }).clicked() {
                                        act = Some(Do::Toggle(r.id.clone()));
                                    }
                                    if ui.small_button("Edit").clicked() {
                                        act = Some(Do::Edit(r.clone()));
                                    }
                                    ui.menu_button("⋯", |ui| {
                                        if ui.button("Invoices made").clicked() {
                                            act = Some(Do::History(r.id.clone(), r.client_name.clone()));
                                            ui.close();
                                        }
                                        if ui.button(RichText::new("Delete").color(theme::RED)).clicked() {
                                            act = Some(Do::Delete(r.id.clone()));
                                            ui.close();
                                        }
                                    });
                                });
                            });
                        });
                    });
            });
            match act {
                None => {}
                Some(Do::History(id, name)) => match recurring::history(session.db().conn(), &id) {
                    Ok(list) if list.is_empty() => notices.push(notice("No invoices have been generated yet from this schedule", false)),
                    Ok(list) => self.history = Some((name, list)),
                    Err(e) => notices.push(notice(e.to_string(), true)),
                },
                Some(Do::Toggle(id)) => {
                    match session.db().write(|tx| recurring::toggle(tx, &id)) {
                        Ok(active) => notices.push(notice(format!("Recurring invoice {}", if active { "activated" } else { "paused" }), false)),
                        Err(e) => notices.push(notice(e.to_string(), true)),
                    }
                    self.refresh();
                }
                Some(Do::Edit(r)) => match RecurringForm::new(session, Some(&r)) {
                    Ok(f) => self.form = Some(f),
                    Err(e) => notices.push(notice(e, true)),
                },
                Some(Do::Now(id)) => self.confirm = Some(Confirm::new("Generate invoice", "Generate the next invoice now?", "Generate", false, Act::GenerateNow(id))),
                Some(Do::Delete(id)) => {
                    self.confirm = Some(Confirm::new("Delete recurring invoice", "Are you sure you want to delete this recurring invoice schedule?", "Delete", true, Act::Delete(id)))
                }
            }
        }
        self.dialogs(ui, session, settings, notices, &date_format);
    }

    /// Makes the invoices that are due today, and emails the auto-send ones.
    fn check_due(&mut self, session: &Session, notices: &mut Vec<Notice>) {
        let today = chrono::Local::now().date_naive();
        let mut db = session.db();
        match db.write(|tx| recurring::run_due(tx, today)) {
            Ok(made) if made.is_empty() => notices.push(notice("No due invoices found. All recurring invoices are up to date!", false)),
            Ok(made) => {
                let numbers: Vec<&str> = made.iter().map(|g| g.invoice_number.as_str()).collect();
                notices.push(notice(format!("Generated {} invoice(s): {}", made.len(), numbers.join(", ")), false));
                for (number, result) in inv_infra::mail::send_auto_recurring(&mut db, &session.dir, &made) {
                    match result {
                        Ok(sent) => notices.push(notice(format!("{number}: {sent}"), false)),
                        Err(why) => notices.push(notice(format!("{number}: {why}"), true)),
                    }
                }
            }
            Err(e) => notices.push(notice(e.to_string(), true)),
        }
        drop(db);
        self.refresh();
    }

    fn dialogs(&mut self, ui: &mut Ui, session: &Session, settings: &mut AppSettings, notices: &mut Vec<Notice>, date_format: &str) {
        if let Some(form) = &mut self.form {
            let mut show_costs = settings.show_costs;
            let result = recurring_form(ui, form, &mut show_costs);
            if show_costs != settings.show_costs {
                settings.show_costs = show_costs;
                let _ = settings.save(&session.dir);
            }
            match result {
                FormResult::Open => {}
                FormResult::Cancel => self.form = None,
                FormResult::Save(input) => {
                    let id = form.id.clone();
                    let saved = session.db().write(|tx| match &id {
                        Some(id) => recurring::update(tx, id, &input),
                        None => recurring::create(tx, &input),
                    });
                    match saved {
                        Ok(_) => {
                            notices.push(notice(if id.is_some() { "Recurring invoice updated" } else { "Recurring invoice created" }, false));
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
                Answer::Yes(Act::Delete(id)) => {
                    self.confirm = None;
                    match session.db().write(|tx| recurring::delete(tx, &id)) {
                        Ok(()) => notices.push(notice("Recurring invoice deleted", false)),
                        Err(e) => notices.push(notice(e.to_string(), true)),
                    }
                    self.refresh();
                }
                Answer::Yes(Act::GenerateNow(id)) => {
                    self.confirm = None;
                    let today = chrono::Local::now().date_naive();
                    match session.db().write(|tx| recurring::generate_now(tx, &id, today)) {
                        Ok(g) => notices.push(notice(format!("Invoice {} generated", g.invoice_number), false)),
                        Err(e) => notices.push(notice(e.to_string(), true)),
                    }
                    self.refresh();
                }
            }
        }
        if let Some((name, list)) = &self.history {
            let mut close = false;
            let modal = egui::Modal::new(egui::Id::unique("recurring-history")).show(ui.ctx(), |ui| {
                ui.set_width(520.0);
                ui.label(RichText::new(format!("Invoices made for {name}")).font(theme::strong(17.0)));
                ui.add_space(8.0);
                egui::Grid::new("history").num_columns(4).striped(true).spacing([20.0, 6.0]).show(ui, |ui| {
                    for inv in list {
                        ui.label(RichText::new(&inv.number).font(theme::strong(13.5)));
                        ui.label(format_stored(&inv.date, date_format));
                        ui.label(format_currency(inv.total, &inv.currency));
                        ui.label(inv.status.as_str());
                        ui.end_row();
                    }
                });
                ui.add_space(10.0);
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
            if close || modal.should_close() {
                self.history = None;
            }
        }
    }
}

enum FormResult {
    Open,
    Cancel,
    Save(RecurringInput),
}

fn recurring_form(ui: &mut Ui, form: &mut RecurringForm, show_costs: &mut bool) -> FormResult {
    let mut result = FormResult::Open;
    let max_height = ui.ctx().content_rect().height() * 0.85;
    // A click outside doesn't close this form; Cancel does
    egui::Modal::new(egui::Id::unique("recurring-form")).show(ui.ctx(), |ui| {
        ui.set_width(1040.0);
        ui.label(RichText::new(if form.id.is_some() { "Edit recurring invoice" } else { "Create recurring invoice" }).font(theme::strong(18.0)));
        ui.add_space(10.0);
        egui::ScrollArea::vertical().max_height(max_height).min_scrolled_height(max_height.min(640.0)).auto_shrink([false, true]).show(ui, |ui| {
            let fmt = form.business.date_format.clone();
            egui::Grid::new("rec-head").num_columns(4).spacing([12.0, 9.0]).show(ui, |ui| {
                ui.label("Client *");
                let name = form.clients.iter().find(|c| c.id == form.client_id).map(|c| c.name.clone()).unwrap_or_else(|| "Choose a client".into());
                // The client of an existing schedule stays as it is (as in the original)
                ui.add_enabled_ui(form.id.is_none(), |ui| {
                    egui::ComboBox::from_id_salt("rec-client").width(300.0).selected_text(name).show_ui(ui, |ui| {
                        for c in &form.clients {
                            ui.selectable_value(&mut form.client_id, c.id.clone(), &c.name);
                        }
                    });
                });
                ui.label("Frequency *");
                ui.horizontal(|ui| {
                    ui.label("Every");
                    ui.add(egui::DragValue::new(&mut form.interval).range(1..=365));
                    egui::ComboBox::from_id_salt("rec-freq").width(120.0).selected_text(frequency_label(form.frequency)).show_ui(ui, |ui| {
                        for f in Frequency::ALL {
                            ui.selectable_value(&mut form.frequency, f, frequency_label(f));
                        }
                    });
                });
                ui.end_row();
                ui.label("Start date *");
                date_picker(ui, &mut form.start, "rec-start", &fmt);
                ui.label("End date");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut form.has_end, "");
                    if form.has_end {
                        date_picker(ui, &mut form.end, "rec-end", &fmt);
                    } else {
                        ui.label(RichText::new("No end date").color(theme::MUTED));
                    }
                });
                ui.end_row();
                ui.label("Due after *");
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut form.due_days).range(1..=365).suffix(" days"));
                    ui.label(RichText::new("from the day each invoice is made").color(theme::MUTED));
                });
                ui.label("");
                ui.checkbox(&mut form.auto_send, "Email each invoice to the client automatically")
                    .on_hover_text("When it's made, the invoice is emailed with its PDF and marked Sent. If it can't be sent (e.g. email isn't set up), it stays a draft and you're told.");
                ui.end_row();
            });
            ui.add_space(6.0);
            let dates: Vec<String> = form.preview().into_iter().map(|d| format_date(d, &fmt)).collect();
            ui.label(RichText::new(format!("Invoice dates: {}{}", dates.join(", "), if dates.len() == 5 { ", ..." } else { "" })).small().color(theme::MUTED));
            ui.add_space(8.0);
            ui.label("Job / site (optional: job name and/or address)");
            ui.add(TextEdit::multiline(&mut form.site).desired_width(f32::INFINITY).desired_rows(2).char_limit(500));
            ui.add_space(10.0);
            form.lines.show(ui, "recurring", &form.services, &form.business.currency.clone(), show_costs);
            ui.add_space(12.0);
            let b = &form.business;
            let mut tax = 0.0;
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(560.0);
                    ui.label("Notes");
                    ui.add(TextEdit::multiline(&mut form.notes).desired_width(540.0).desired_rows(4));
                });
                ui.vertical(|ui| {
                    tax = totals(ui, &form.lines.lines(), &mut form.tax, b.tax_enabled, b.tax_rate, &b.tax_name, &b.currency, *show_costs);
                });
            });
            if let Some(e) = &form.error {
                ui.add_space(6.0);
                ui.label(RichText::new(e).color(theme::RED));
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let save = if form.id.is_some() { "Save changes" } else { "Create recurring invoice" };
                if ui.button(RichText::new(save).font(theme::strong(14.0))).clicked() {
                    if form.client_id.is_empty() {
                        form.error = Some("Choose a client".into());
                    } else {
                        match form.lines.checked() {
                            Ok(items) => {
                                result = FormResult::Save(RecurringInput {
                                    client_id: form.client_id.clone(),
                                    frequency: form.frequency,
                                    interval_count: form.interval.max(1),
                                    start_date: iso(form.start),
                                    end_date: if form.has_end { iso(form.end) } else { String::new() },
                                    due_days: form.due_days,
                                    auto_send: form.auto_send,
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
