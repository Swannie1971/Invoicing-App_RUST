//! Clients: the list (search, show archived), add/edit, statement (view or email), and delete,
//! which offers to archive a client with history instead. As in the original's Clients tab.

use egui::{RichText, TextEdit, Ui};
use egui_extras::{Column, TableBuilder};
use inv_infra::store::StoreError;
use inv_infra::store::clients::{self, Client, ClientInput, History};

use super::common::{Answer, Confirm, EmailDialog, EmailFor, EmailResult, matches, notice, open_pdf, page_header, search_box};
use crate::session::{Notice, Session};
use crate::theme::{self, icon};
use crate::widgets;

#[derive(Clone)]
enum Action {
    Delete(String),
    Archive(String),
}

#[derive(Default)]
pub struct ClientsPage {
    list: Option<Vec<Client>>,
    search: String,
    show_archived: bool,
    form: Option<ClientForm>,
    confirm: Option<Confirm<Action>>,
    email: Option<EmailDialog>,
}

struct ClientForm {
    /// None = a new client.
    id: Option<String>,
    input: ClientInput,
    error: Option<String>,
}

fn plural(n: i64, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

impl ClientsPage {
    /// Read the list again next time (after a change elsewhere).
    /// Debug builds only (DN_SHOT): open the Add form.
    #[cfg(debug_assertions)]
    pub fn debug_open_form(&mut self) {
        self.form = Some(ClientForm { id: None, input: ClientInput::default(), error: None });
    }

    pub fn refresh(&mut self) {
        self.list = None;
    }

    pub fn show(&mut self, ui: &mut Ui, session: &Session, notices: &mut Vec<Notice>) {
        if self.list.is_none() {
            match clients::all(session.db().conn()) {
                Ok(list) => self.list = Some(list),
                Err(e) => notices.push(notice(format!("Couldn't read the clients: {e}"), true)),
            }
        }
        let all = self.list.clone().unwrap_or_default();

        page_header(ui, "Clients", |ui| {
            if ui.button(widgets::icon_text(icon::ADD, "Add client")).clicked() {
                self.form = Some(ClientForm { id: None, input: ClientInput::default(), error: None });
            }
            ui.checkbox(&mut self.show_archived, "Show archived");
        });
        search_box(ui, &mut self.search, "Search name, email, company or phone...");
        ui.add_space(8.0);

        let archived = all.iter().filter(|c| c.archived).count();
        let shown: Vec<&Client> = all
            .iter()
            .filter(|c| self.show_archived || !c.archived)
            .filter(|c| matches(&self.search, &[&c.name, &c.email, &c.company, &c.phone]))
            .collect();

        if all.iter().all(|c| c.archived && !self.show_archived) {
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                if archived > 0 {
                    ui.label(RichText::new("No active clients").font(theme::strong(15.0)));
                    ui.label(RichText::new(format!("{archived} archived client{} hidden. Tick \"Show archived\" to see them.", if archived == 1 { " is" } else { "s are" })).color(theme::MUTED));
                } else {
                    ui.label(RichText::new("No clients yet").font(theme::strong(15.0)));
                    ui.label(RichText::new("Add your first client to get started.").color(theme::MUTED));
                }
            });
        } else {
            ui.label(RichText::new(format!("{} of {}", shown.len(), all.iter().filter(|c| self.show_archived || !c.archived).count())).small().color(theme::FAINT));
            self.table(ui, session, &shown, notices);
        }

        self.dialogs(ui, session, notices);
    }

    fn table(&mut self, ui: &mut Ui, session: &Session, shown: &[&Client], notices: &mut Vec<Notice>) {
        let mut edit = None;
        let mut statement = None;
        let mut email = None;
        let mut delete = None;
        let mut restore = None;
        theme::card_frame().show(ui, |ui| {
            TableBuilder::new(ui)
                .striped(true)
                .column(Column::remainder().at_least(160.0))
                .column(Column::remainder().at_least(160.0))
                .column(Column::remainder().at_least(120.0))
                .column(Column::auto().at_least(110.0))
                .column(Column::exact(300.0))
                .header(26.0, |mut h| {
                    for t in ["NAME", "EMAIL", "COMPANY", "PHONE", ""] {
                        h.col(|ui| {
                            ui.label(RichText::new(t).font(theme::strong(11.0)).color(theme::FAINT));
                        });
                    }
                })
                .body(|body| {
                    body.rows(34.0, shown.len(), |mut row| {
                        let c = shown[row.index()];
                        let dim = |t: &str| if c.archived { RichText::new(t).color(theme::MUTED) } else { RichText::new(t) };
                        row.col(|ui| { ui.horizontal(|ui| {
                            ui.label(dim(&c.name));
                            if c.archived {
                                widgets::pill(ui, "Archived", theme::FAINT);
                            }
                        }); });
                        row.col(|ui| {
                            ui.label(dim(&c.email));
                        });
                        row.col(|ui| {
                            ui.label(dim(if c.company.is_empty() { "-" } else { &c.company }));
                        });
                        row.col(|ui| {
                            ui.label(dim(if c.phone.is_empty() { "-" } else { &c.phone }));
                        });
                        row.col(|ui| { ui.horizontal(|ui| {
                            if ui.small_button("Statement").on_hover_text("Open the client's statement").clicked() {
                                statement = Some(c.id.clone());
                            }
                            if ui.small_button("Email").on_hover_text("Email the statement to the client").clicked() {
                                email = Some(c.id.clone());
                            }
                            if c.archived {
                                if ui.small_button("Restore").clicked() {
                                    restore = Some(c.id.clone());
                                }
                            } else {
                                if ui.small_button("Edit").clicked() {
                                    edit = Some((*c).clone());
                                }
                                if ui.small_button(RichText::new("Delete").color(theme::RED)).clicked() {
                                    delete = Some(c.id.clone());
                                }
                            }
                        }); });
                    });
                });
        });

        let today = chrono::Local::now().date_naive();
        if let Some(c) = edit {
            let input = ClientInput { name: c.name, email: c.email, company: c.company, address: c.address, phone: c.phone };
            self.form = Some(ClientForm { id: Some(c.id), input, error: None });
        }
        if let Some(id) = statement {
            // Overdue statuses are brought up to date first, as the original does
            let mut db = session.db();
            let _ = db.write(|tx| inv_infra::store::invoices::mark_overdue(tx, today));
            match inv_infra::documents::statement(db.conn(), &session.dir, &id, today).map_err(|e| e.to_string()).and_then(|pdf| open_pdf(&pdf)) {
                Ok(()) => {}
                Err(e) => notices.push(notice(e, true)),
            }
        }
        if let Some(id) = email {
            match EmailDialog::open(session, "Email statement", EmailFor::Statement { client_id: id }) {
                Ok(d) => self.email = Some(d),
                Err(e) => notices.push(notice(e, true)),
            }
        }
        if let Some(id) = delete {
            self.confirm = Some(Confirm::new("Delete client", "Are you sure you want to delete this client?", "Delete", true, Action::Delete(id)));
        }
        if let Some(id) = restore {
            match session.db().write(|tx| clients::restore(tx, &id)) {
                Ok(()) => notices.push(notice("Client restored. Paused recurring invoices stay paused until you resume them.", false)),
                Err(e) => notices.push(notice(e.to_string(), true)),
            }
            self.refresh();
        }
    }

    fn dialogs(&mut self, ui: &mut Ui, session: &Session, notices: &mut Vec<Notice>) {
        if let Some(form) = &mut self.form {
            match client_form(ui, form) {
                FormResult::Open => {}
                FormResult::Cancel => self.form = None,
                FormResult::Save => {
                    let input = form.input.clone();
                    let id = form.id.clone();
                    let saved = session.db().write(|tx| match &id {
                        Some(id) => clients::update(tx, id, &input),
                        None => clients::create(tx, &input),
                    });
                    match saved {
                        Ok(_) => {
                            notices.push(notice(if id.is_some() { "Client updated" } else { "Client added" }, false));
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
                Answer::Yes(Action::Delete(id)) => {
                    self.confirm = None;
                    let result = session.db().write(|tx| clients::delete(tx, &id));
                    match result {
                        Ok(()) => {
                            notices.push(notice("Client deleted", false));
                            self.refresh();
                        }
                        // Has history: offer to archive instead
                        Err(StoreError::Refused(_)) => {
                            let history = clients::history(session.db().conn(), &id).unwrap_or_default();
                            self.confirm = Some(Confirm::new("Archive client", archive_message(&history), "Archive", false, Action::Archive(id)));
                        }
                        Err(e) => notices.push(notice(e.to_string(), true)),
                    }
                }
                Answer::Yes(Action::Archive(id)) => {
                    self.confirm = None;
                    match session.db().write(|tx| clients::archive(tx, &id)) {
                        Ok(0) => notices.push(notice("Client archived", false)),
                        Ok(n) => notices.push(notice(format!("Client archived and {n} recurring invoice(s) paused"), false)),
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
                }
            }
        }
    }
}

/// The original's wording for "can't delete, archive instead?".
fn archive_message(h: &History) -> String {
    let parts: Vec<String> = [(h.invoices, "invoice"), (h.quotes, "quote"), (h.payments, "payment"), (h.recurring, "recurring invoice")]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, w)| plural(n, w))
        .collect();
    format!(
        "This client has {}, so they can't be deleted without losing that history. Archive them instead? Archived clients are hidden, but their invoices, payments and statements stay{}",
        if parts.is_empty() { "history".to_string() } else { parts.join(", ") },
        if h.recurring > 0 { ", and their recurring invoices are paused." } else { "." }
    )
}

enum FormResult {
    Open,
    Cancel,
    Save,
}

fn client_form(ui: &mut Ui, form: &mut ClientForm) -> FormResult {
    let mut result = FormResult::Open;
    let modal = egui::Modal::new(egui::Id::unique("client-form")).show(ui.ctx(), |ui| {
        ui.set_width(520.0);
        ui.label(RichText::new(if form.id.is_some() { "Edit client" } else { "Add client" }).font(theme::strong(18.0)));
        ui.add_space(10.0);
        egui::Grid::new("client-grid").num_columns(2).spacing([12.0, 9.0]).show(ui, |ui| {
            let i = &mut form.input;
            for (label, value, hint) in [
                ("Name *", &mut i.name, ""),
                ("Email *", &mut i.email, ""),
                ("Company", &mut i.company, ""),
                ("Phone", &mut i.phone, ""),
            ] {
                ui.label(label);
                ui.add(TextEdit::singleline(value).hint_text(hint).desired_width(380.0));
                ui.end_row();
            }
            ui.label("Address");
            ui.add(TextEdit::multiline(&mut i.address).desired_width(380.0).desired_rows(3));
            ui.end_row();
        });
        if let Some(e) = &form.error {
            ui.add_space(6.0);
            ui.label(RichText::new(e).color(theme::RED));
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new("Save client").font(theme::strong(14.0))).clicked() {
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
