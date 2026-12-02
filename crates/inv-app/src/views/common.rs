//! Pieces the pages share: opening a PDF in the PDF viewer, saving a file, a confirm dialog and
//! the email form.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

use egui::{RichText, TextEdit, Ui};
use inv_core::email::Draft;
use inv_infra::documents::Pdf;

use crate::session::{Notice, Session};
use crate::theme;

/// Where opened PDFs go: a folder of our own in %TEMP%, emptied when the app locks or closes
/// (the PDFs hold the business's data, which is otherwise kept encrypted).
pub fn temp_dir() -> PathBuf {
    std::env::temp_dir().join("DN Invoicing")
}

pub fn clear_temp() {
    let _ = std::fs::remove_dir_all(temp_dir());
}

/// Opens a file with its usual program (the PDF viewer for a PDF).
fn shell_open(path: &std::path::Path) -> bool {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, file) = (wide("open"), wide(&path.display().to_string()));
    let result = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
    // ShellExecute returns a value above 32 on success
    result as usize > 32
}

/// Opens a folder in File Explorer.
pub fn open_folder(path: &std::path::Path) -> Result<(), String> {
    let _ = std::fs::create_dir_all(path);
    if shell_open(path) { Ok(()) } else { Err(format!("Windows couldn't open {}", path.display())) }
}

/// Shows a PDF in the PDF viewer (via a temporary copy).
pub fn open_pdf(pdf: &Pdf) -> Result<(), String> {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(&pdf.file_name);
    std::fs::write(&file, &pdf.bytes).map_err(|e| format!("Couldn't write the PDF: {e}"))?;
    if shell_open(&file) { Ok(()) } else { Err("Windows couldn't open the PDF. Is a PDF viewer installed?".into()) }
}

/// Asks where to save a file, and saves it. Returns where, or None if cancelled.
pub fn save_as(file_name: &str, bytes: &[u8], filter_name: &str, extension: &str) -> Result<Option<PathBuf>, String> {
    let Some(path) = rfd::FileDialog::new().set_file_name(file_name).add_filter(filter_name, &[extension]).save_file() else {
        return Ok(None);
    };
    std::fs::write(&path, bytes).map_err(|e| format!("Couldn't save {}: {e}", path.display()))?;
    Ok(Some(path))
}

/// A yes/no question in a dialog.
pub struct Confirm<T> {
    pub title: String,
    pub message: String,
    pub yes: String,
    pub danger: bool,
    /// What to do on "yes".
    pub action: T,
}

pub enum Answer<T> {
    Waiting,
    No,
    Yes(T),
}

impl<T: Clone> Confirm<T> {
    pub fn new(title: &str, message: impl Into<String>, yes: &str, danger: bool, action: T) -> Self {
        Self { title: title.into(), message: message.into(), yes: yes.into(), danger, action }
    }

    pub fn show(&self, ui: &mut Ui) -> Answer<T> {
        let mut answer = Answer::Waiting;
        let modal = egui::Modal::new(egui::Id::unique(("confirm", &self.title))).show(ui.ctx(), |ui| {
            ui.set_width(440.0);
            ui.label(RichText::new(&self.title).font(theme::strong(17.0)));
            ui.add_space(8.0);
            ui.add(egui::Label::new(&self.message).wrap());
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let text = RichText::new(&self.yes).font(theme::strong(14.0));
                let text = if self.danger { text.color(theme::RED) } else { text };
                if ui.button(text).clicked() {
                    answer = Answer::Yes(self.action.clone());
                }
                if ui.button("Cancel").clicked() {
                    answer = Answer::No;
                }
            });
        });
        if modal.should_close() && matches!(answer, Answer::Waiting) {
            answer = Answer::No;
        }
        answer
    }
}

/// What an email is for, so the form knows how to send it.
#[derive(Clone, Debug)]
#[allow(dead_code)] // invoices, quotes, credit notes and reminders: phase 4 steps 3-4
pub enum EmailFor {
    Statement { client_id: String },
    Invoice { id: String },
    Quote { id: String },
    CreditNote { id: String },
    Reminder { id: String },
}

/// The email form: To, CC, Subject and Message, prefilled from the draft; sends in the
/// background with a fresh PDF attached.
pub struct EmailDialog {
    title: String,
    what: EmailFor,
    form: Draft,
    error: Option<String>,
    sending: Option<Receiver<Result<String, String>>>,
}

pub enum EmailResult {
    Open,
    Closed,
    /// Sent, with the message to show.
    Sent(String),
}

impl EmailDialog {
    /// Opens the form with the draft for `what`. An error (e.g. "This client has no sent
    /// invoices yet") is returned instead of a form.
    pub fn open(session: &Session, title: &str, what: EmailFor) -> Result<EmailDialog, String> {
        let today = chrono::Local::now().date_naive();
        let db = session.db();
        let conn = db.conn();
        let draft = match &what {
            EmailFor::Statement { client_id } => inv_infra::mail::statement_draft(conn, client_id, today),
            EmailFor::Invoice { id } => inv_infra::mail::invoice_draft(conn, id),
            EmailFor::Quote { id } => inv_infra::mail::quote_draft(conn, id),
            EmailFor::CreditNote { id } => inv_infra::mail::credit_note_draft(conn, id),
            EmailFor::Reminder { id } => inv_infra::mail::reminder_draft(conn, id, today),
        }
        .map_err(|e| e.to_string())?;
        if inv_infra::mail::settings(conn).map_err(|e| e.to_string())?.is_none() {
            return Err("Fill in the email settings under Business info first".into());
        }
        Ok(EmailDialog { title: title.into(), what, form: draft, error: None, sending: None })
    }

    pub fn show(&mut self, ui: &mut Ui, session: &Session) -> EmailResult {
        let mut result = EmailResult::Open;
        // A send in progress: wait for its answer
        if let Some(rx) = &self.sending {
            match rx.try_recv() {
                Ok(Ok(message)) => return EmailResult::Sent(message),
                Ok(Err(e)) => {
                    self.error = Some(e);
                    self.sending = None;
                }
                Err(_) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(100)),
            }
        }
        let busy = self.sending.is_some();
        let modal = egui::Modal::new(egui::Id::unique("email-dialog")).show(ui.ctx(), |ui| {
            ui.set_width(620.0);
            ui.label(RichText::new(&self.title).font(theme::strong(18.0)));
            ui.add_space(10.0);
            ui.add_enabled_ui(!busy, |ui| {
                egui::Grid::new("email-form").num_columns(2).spacing([12.0, 9.0]).show(ui, |ui| {
                    ui.label("To");
                    ui.add(TextEdit::singleline(&mut self.form.to).desired_width(500.0).hint_text("Separate several addresses with commas"));
                    ui.end_row();
                    ui.label("CC");
                    ui.add(TextEdit::singleline(&mut self.form.cc).desired_width(500.0).hint_text("Optional"));
                    ui.end_row();
                    ui.label("Subject");
                    ui.add(TextEdit::singleline(&mut self.form.subject).desired_width(500.0));
                    ui.end_row();
                });
                ui.add_space(6.0);
                ui.add(TextEdit::multiline(&mut self.form.message).desired_width(f32::INFINITY).desired_rows(10));
            });
            ui.label(RichText::new("The document is attached as a PDF, made fresh when it's sent.").small().color(theme::FAINT));
            if let Some(e) = &self.error {
                ui.add_space(6.0);
                ui.label(RichText::new(e).color(theme::RED));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if busy {
                    ui.spinner();
                    ui.label("Sending...");
                } else {
                    if ui.button(RichText::new("Send").font(theme::strong(14.0))).clicked() {
                        self.send(session);
                    }
                    if ui.button("Cancel").clicked() {
                        result = EmailResult::Closed;
                    }
                }
            });
        });
        if modal.should_close() && !busy {
            result = EmailResult::Closed;
        }
        result
    }

    /// Sends in the background (the mail server can take a few seconds).
    fn send(&mut self, session: &Session) {
        self.error = None;
        let (tx, rx) = channel();
        let db = session.shared_db();
        let dir = session.dir.clone();
        let (what, form) = (self.what.clone(), self.form.clone());
        std::thread::spawn(move || {
            let today = chrono::Local::now().date_naive();
            let mut db = db.lock().unwrap_or_else(|e| e.into_inner());
            let edited = Some(&form);
            let r = match what {
                EmailFor::Statement { client_id } => inv_infra::mail::send_statement(&mut db, &dir, &client_id, edited, today),
                EmailFor::Invoice { id } => inv_infra::mail::send_invoice(&mut db, &dir, &id, edited),
                EmailFor::Quote { id } => inv_infra::mail::send_quote(&mut db, &dir, &id, edited),
                EmailFor::CreditNote { id } => inv_infra::mail::send_credit_note(&mut db, &dir, &id, edited),
                EmailFor::Reminder { id } => inv_infra::mail::send_reminder(&mut db, &dir, &id, edited, today),
            };
            let _ = tx.send(r.map_err(|e| e.to_string()));
        });
        self.sending = Some(rx);
    }
}

/// A green or red message for the notice bar.
pub fn notice(text: impl Into<String>, is_error: bool) -> Notice {
    Notice { text: text.into(), is_error, at: std::time::Instant::now() }
}

/// A page title with buttons on the right.
pub fn page_header(ui: &mut Ui, title: &str, buttons: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.heading(title);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), buttons);
    });
    ui.add_space(theme::GAP);
}

/// A search box. Returns true if it changed.
pub fn search_box(ui: &mut Ui, text: &mut String, hint: &str) -> bool {
    ui.add(TextEdit::singleline(text).hint_text(hint).desired_width(360.0)).changed()
}

/// Whether any of `fields` contains every word of `query` (ignoring case).
pub fn matches(query: &str, fields: &[&str]) -> bool {
    let hay = fields.join(" ").to_lowercase();
    query.split_whitespace().all(|w| hay.contains(&w.to_lowercase()))
}

/// An amount as typed: "1234.50", "1 234.50", "1,234.50" or "1234,50". None if it isn't a
/// number. Blank is None too.
pub fn parse_amount(text: &str) -> Option<f64> {
    let t: String = text.trim().chars().filter(|c| !c.is_whitespace()).collect();
    if t.is_empty() {
        return None;
    }
    let t = match (t.contains('.'), t.matches(',').count()) {
        (true, _) => t.replace(',', ""),
        (false, 1) => t.replace(',', "."),
        (false, _) => t.replace(',', ""),
    };
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// An amount for an input box: "1234.5" -> "1234.50".
pub fn amount_text(v: f64) -> String {
    inv_core::money::to_fixed_2(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_as_typed() {
        assert_eq!(parse_amount("1234.50"), Some(1234.5));
        assert_eq!(parse_amount(" 1 234,50 "), Some(1234.5));
        assert_eq!(parse_amount("1,234.50"), Some(1234.5));
        assert_eq!(parse_amount("12,5"), Some(12.5));
        assert_eq!(parse_amount("1,234,567"), Some(1234567.0));
        assert_eq!(parse_amount(""), None);
        assert_eq!(parse_amount("abc"), None);
        assert!(matches("ali co", &["Alice", "Acme Co"]));
        assert!(!matches("bob", &["Alice"]));
    }
}

/// A date picker button for a chrono date (egui's picker works with jiff dates), showing the
/// date in the business's date format.
pub fn date_picker(ui: &mut Ui, date: &mut chrono::NaiveDate, id: &str, date_format: &str) -> egui::Response {
    use chrono::Datelike;
    let format = match date_format {
        "MM/DD/YYYY" => "%m/%d/%Y",
        "DD/MM/YYYY" => "%d/%m/%Y",
        "MMM D, YYYY" => "%b %-d, %Y",
        _ => "%Y/%m/%d",
    };
    let mut d = jiff::civil::Date::new(date.year() as i16, date.month() as i8, date.day() as i8).unwrap_or_default();
    let r = ui.add(egui_extras::DatePickerButton::new(&mut d).id_salt(id).format(format));
    if let Some(n) = chrono::NaiveDate::from_ymd_opt(d.year() as i32, d.month() as u32, d.day() as u32) {
        *date = n;
    }
    r
}

/// A figure in a card: title, big value, and an optional line under it.
pub fn stat_card(ui: &mut Ui, title: &str, value: &str, sub: Option<&str>) {
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        // Room for a two-line note, so a row of cards lines up
        ui.set_min_height(96.0);
        // Not justified (ui.columns justifies, which stretches the note's words)
        ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| stat_card_contents(ui, title, value, sub));
    });
}

fn stat_card_contents(ui: &mut Ui, title: &str, value: &str, sub: Option<&str>) {
    ui.label(RichText::new(title.to_uppercase()).font(theme::strong(11.0)).color(theme::FAINT));
    ui.add_space(4.0);
    ui.label(RichText::new(value).font(theme::strong(22.0)));
    ui.label(RichText::new(sub.unwrap_or(" ")).small().color(theme::MUTED));
}

/// A list table: rows' contents centred vertically (text, pills and buttons line up), and text
/// too long for its column cut short with "…" rather than spilling out of the row.
pub fn table(ui: &mut Ui) -> egui_extras::TableBuilder<'_> {
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
    egui_extras::TableBuilder::new(ui).cell_layout(egui::Layout::left_to_right(egui::Align::Center))
}

/// The card around a list. If the window is too narrow for the list's columns, it scrolls
/// sideways instead of running off the edge.
pub fn list_card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    theme::card_frame().show(ui, |ui| {
        egui::ScrollArea::horizontal().id_salt("list-card").auto_shrink([false, true]).show(ui, add);
    });
}

/// Lines stacked in a table cell. A single line isn't stacked, so it stays centred like the
/// rest of the row.
pub fn stack(ui: &mut Ui, several: bool, add: impl FnOnce(&mut Ui)) {
    if several {
        ui.vertical(add);
    } else {
        add(ui);
    }
}

/// An uploaded picture (`/uploads/<file>`) ready for `egui::Image::new`: read from the uploads
/// folder once and handed to egui as bytes. None if there's no such file.
pub fn picture_uri(ctx: &egui::Context, dir: &inv_infra::paths::DataDir, url: &str) -> Option<String> {
    let path = dir.upload_file(url)?;
    let name = path.file_name()?.to_string_lossy().into_owned();
    // The file name is unique per picture (a new upload gets a new name), so it can key the cache
    let uri = format!("bytes://uploads/{name}");
    if ctx.try_load_bytes(&uri).is_err() {
        let bytes = std::fs::read(&path).ok()?;
        ctx.include_bytes(uri.clone(), bytes);
    }
    Some(uri)
}
