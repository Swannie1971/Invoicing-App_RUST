//! Business info: details, logo and document background, currency and date format, tax,
//! payment details, numbering, defaults, email wording, product pictures on documents, overdue
//! reminders and the email (SMTP) settings. As in the original's Business Info tab.

use std::sync::mpsc::{Receiver, channel};

use egui::{RichText, TextEdit, Ui};
use inv_core::email::{Kind, Templates};
use inv_core::money::CURRENCIES;
use inv_infra::email::SmtpSettings;
use inv_infra::store::business::{self, BusinessInfo};
use inv_infra::uploads;

use super::common::{notice, page_header};
use crate::session::{Notice, Session};
use crate::theme;

const DATE_FORMATS: [(&str, &str); 4] = [
    ("YYYY/MM/DD", "2026/10/02 (year/month/day)"),
    ("MM/DD/YYYY", "10/02/2026 (US: month/day/year)"),
    ("DD/MM/YYYY", "02/10/2026 (day/month/year)"),
    ("MMM D, YYYY", "Oct 2, 2026"),
];
/// The emails, in the original's order.
const EMAILS: [(Kind, &str); 5] = [(Kind::Invoice, "Invoice"), (Kind::Quote, "Quote"), (Kind::Reminder, "Overdue reminder"), (Kind::Statement, "Statement"), (Kind::Credit, "Credit note")];

struct Form {
    info: BusinessInfo,
    saved: BusinessInfo,
    /// (kind, subject, message), in `EMAILS` order
    wording: Vec<(Kind, String, String)>,
    saved_wording: Vec<(Kind, String, String)>,
    email_kind: usize,
}

impl Form {
    fn load(session: &Session) -> Result<Self, String> {
        let info = business::get(session.db().conn()).map_err(|e| e.to_string())?;
        let templates = Templates::from_json(info.email_templates.as_deref());
        let wording: Vec<_> = EMAILS.iter().map(|(k, _)| {
            let (s, m) = templates.get(*k);
            (*k, s, m)
        }).collect();
        Ok(Self { saved: info.clone(), info, saved_wording: wording.clone(), wording, email_kind: 0 })
    }

    fn changed(&self) -> bool {
        self.info != self.saved || self.wording != self.saved_wording
    }
}

#[derive(Default)]
pub struct BusinessPage {
    form: Option<Form>,
    smtp_test: Option<Receiver<Result<String, String>>>,
    smtp_result: Option<(String, bool)>,
    reminders: Option<Receiver<String>>,
    reminders_result: Option<String>,
}

impl BusinessPage {
    /// Read again on arrival: numbering moves on as documents are made elsewhere.
    pub fn refresh(&mut self) {
        self.form = None;
        self.smtp_result = None;
        self.reminders_result = None;
    }

    pub fn show(&mut self, ui: &mut Ui, session: &Session, notices: &mut Vec<Notice>) {
        if self.form.is_none() {
            match Form::load(session) {
                Ok(f) => self.form = Some(f),
                Err(e) => notices.push(notice(format!("Couldn't read the business info: {e}"), true)),
            }
        }
        self.poll(ui);
        let Some(form) = &mut self.form else { return };

        let mut save = false;
        page_header(ui, "Business info", |ui| {
            save |= ui.button(RichText::new("Save").font(theme::strong(14.0))).clicked();
            if form.changed() {
                ui.label(RichText::new("Unsaved changes").color(theme::AMBER));
            }
        });

        let mut picture: Option<(uploads::Kind, Option<Vec<u8>>)> = None;
        let mut test_smtp = false;
        let mut send_reminders = false;
        #[cfg_attr(not(debug_assertions), allow(unused_mut))]
        let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        // DN_SHOT_SCROLL: start scrolled down, to see the lower part in a screenshot
        #[cfg(debug_assertions)]
        if let Some(y) = std::env::var("DN_SHOT_SCROLL").ok().and_then(|v| v.parse::<f32>().ok()) {
            scroll = scroll.vertical_scroll_offset(y);
        }
        scroll.show(ui, |ui| {
            let info = &mut form.info;
            let w = 460.0;

            card(ui, "Your business", None, |ui| {
                grid(ui, "biz-details", |ui| {
                    ui.label("Logo");
                    ui.horizontal(|ui| {
                        image_preview(ui, session, info.logo.as_deref(), 64.0);
                        if ui.button("Choose logo...").clicked() {
                            picture = choose(uploads::Kind::Logo, notices);
                        }
                        if info.logo.is_some() && ui.button("Remove logo").clicked() {
                            picture = Some((uploads::Kind::Logo, None));
                        }
                    });
                    ui.end_row();
                    ui.label("");
                    muted(ui, "A square PNG or JPG works best, 2 MB at most. Saved straight away.");
                    ui.end_row();
                    ui.label("Document background");
                    ui.horizontal(|ui| {
                        image_preview(ui, session, info.background.as_deref(), 64.0);
                        if ui.button("Choose background...").clicked() {
                            picture = choose(uploads::Kind::Background, notices);
                        }
                        if info.background.is_some() && ui.button("Remove background").clicked() {
                            picture = Some((uploads::Kind::Background, None));
                        }
                    });
                    ui.end_row();
                    ui.label("");
                    muted(ui, "A full-page image (e.g. your letterhead) printed behind every page of invoices, quotes and statements. Use a portrait, page-shaped PNG or JPG with light, faded colours so the text stays readable. 10 MB at most. Saved straight away.");
                    ui.end_row();
                    ui.label("Business name *");
                    ui.add(TextEdit::singleline(&mut info.name).desired_width(w));
                    ui.end_row();
                    ui.label("Email");
                    ui.add(TextEdit::singleline(&mut info.email).desired_width(w));
                    ui.end_row();
                    ui.label("Phone");
                    ui.add(TextEdit::singleline(&mut info.phone).desired_width(w));
                    ui.end_row();
                    ui.label("Address");
                    ui.add(TextEdit::multiline(&mut info.address).desired_width(w).desired_rows(3));
                    ui.end_row();
                    ui.label("Currency");
                    ui.vertical(|ui| {
                        let current = CURRENCIES.iter().find(|(c, _, _)| *c == info.currency).map(|c| currency_label(*c)).unwrap_or_else(|| info.currency.clone());
                        egui::ComboBox::from_id_salt("biz-currency").width(w).height(360.0).selected_text(current).show_ui(ui, |ui| {
                            for c in CURRENCIES {
                                ui.selectable_value(&mut info.currency, c.0.to_string(), currency_label(c));
                            }
                        });
                        muted(ui, "Used for all new invoices, quotes, recurring invoices and services. Existing invoices keep the currency they were issued in.");
                    });
                    ui.end_row();
                    ui.label("Date format");
                    ui.vertical(|ui| {
                        let current = DATE_FORMATS.iter().find(|(f, _)| *f == info.date_format).map(|(_, n)| *n).unwrap_or(info.date_format.as_str()).to_string();
                        egui::ComboBox::from_id_salt("biz-date-format").width(w).selected_text(current).show_ui(ui, |ui| {
                            for (format, example) in DATE_FORMATS {
                                ui.selectable_value(&mut info.date_format, format.to_string(), example);
                            }
                        });
                        muted(ui, "How dates are shown in the app, on PDFs and in emails.");
                    });
                    ui.end_row();
                });
            });

            card(ui, "Tax", None, |ui| {
                ui.checkbox(&mut info.tax_enabled, "Enable automatic tax calculation");
                if info.tax_enabled {
                    ui.add_space(6.0);
                    grid(ui, "biz-tax", |ui| {
                        ui.label("Tax rate");
                        ui.add(egui::DragValue::new(&mut info.tax_rate).range(0.0..=100.0).speed(0.1).max_decimals(2).suffix(" %"));
                        ui.end_row();
                        ui.label("Tax name");
                        ui.add(TextEdit::singleline(&mut info.tax_name).desired_width(200.0).hint_text("VAT, GST, Sales Tax, etc."));
                        ui.end_row();
                    });
                }
            });

            card(ui, "Payment details", Some("How clients should pay you. Printed on invoices (until they're paid) and statements."), |ui| {
                ui.label("Payment instructions");
                ui.add(TextEdit::multiline(&mut info.payment_details).desired_width(f32::INFINITY).desired_rows(4).hint_text("e.g. bank name, account number, branch code, reference"));
            });

            let example = format!("{}{:04}", info.invoice_prefix, info.invoice_next_number);
            card(ui, "Document numbering", Some(&format!("New invoices and quotes are numbered in order, e.g. {example}. Numbers already in use are skipped automatically.")), |ui| {
                grid(ui, "biz-numbers", |ui| {
                    for (label, prefix, next) in [
                        ("Invoices", &mut info.invoice_prefix, &mut info.invoice_next_number),
                        ("Quotes", &mut info.quote_prefix, &mut info.quote_next_number),
                        ("Credit notes", &mut info.credit_prefix, &mut info.credit_next_number),
                    ] {
                        ui.label(label);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("prefix").color(theme::MUTED));
                            ui.add(TextEdit::singleline(prefix).desired_width(90.0).char_limit(20));
                            ui.add_space(12.0);
                            ui.label(RichText::new("next number").color(theme::MUTED));
                            ui.add(egui::DragValue::new(next).range(1..=99_999_999));
                        });
                        ui.end_row();
                    }
                });
            });

            card(ui, "Defaults", Some("Filled in on new invoices and quotes. You can still change them on each document."), |ui| {
                grid(ui, "biz-defaults", |ui| {
                    // COD is stored as 0 days: the invoice is due on its own date
                    ui.label("Payment terms");
                    ui.horizontal(|ui| {
                        let mut cod = info.payment_terms_days == 0;
                        if ui.radio_value(&mut cod, false, "").changed() {
                            info.payment_terms_days = 30;
                        }
                        ui.add_enabled(!cod, egui::DragValue::new(&mut info.payment_terms_days).range(1..=365).suffix(" days until an invoice is due"));
                        ui.add_space(16.0);
                        if ui.radio_value(&mut cod, true, "COD (cash on delivery: due on the invoice date)").changed() {
                            info.payment_terms_days = 0;
                        }
                    });
                    ui.end_row();
                    ui.label("Quotes valid for");
                    ui.add(egui::DragValue::new(&mut info.quote_valid_days).range(0..=365).suffix(" days"));
                    ui.end_row();
                    ui.label("Notes on new invoices");
                    ui.add(TextEdit::multiline(&mut info.default_invoice_notes).desired_width(w + 140.0).desired_rows(3).hint_text("e.g. Payment due within 30 days. Thank you for your business."));
                    ui.end_row();
                    ui.label("Notes on new quotes");
                    ui.add(TextEdit::multiline(&mut info.default_quote_notes).desired_width(w + 140.0).desired_rows(3).hint_text("e.g. 50% deposit required to schedule installation."));
                    ui.end_row();
                });
            });

            card(ui, "Email wording", Some("The subject and message filled in when you email a document (you can still edit each email before sending). Words in {curly brackets} are filled in for you."), |ui| {
                grid(ui, "biz-wording", |ui| {
                    ui.label("Email");
                    egui::ComboBox::from_id_salt("biz-email-kind").width(220.0).selected_text(EMAILS[form.email_kind].1).show_ui(ui, |ui| {
                        for (i, (_, label)) in EMAILS.iter().enumerate() {
                            ui.selectable_value(&mut form.email_kind, i, *label);
                        }
                    });
                    ui.end_row();
                    let (kind, subject, message) = &mut form.wording[form.email_kind];
                    ui.label("Subject");
                    ui.add(TextEdit::singleline(subject).desired_width(w + 140.0));
                    ui.end_row();
                    ui.label("Message");
                    ui.add(TextEdit::multiline(message).desired_width(w + 140.0).desired_rows(8));
                    ui.end_row();
                    ui.label("");
                    let names: Vec<String> = kind.placeholders().iter().map(|p| format!("{{{p}}}")).collect();
                    muted(ui, &format!("You can use: {}", names.join(" ")));
                    ui.end_row();
                    ui.label("");
                    if ui.small_button("Restore the original wording").clicked() {
                        let (s, m) = kind.default_template();
                        (*subject, *message) = (s.to_string(), m.to_string());
                        notices.push(notice("Original wording restored. Click Save to keep it.", false));
                    }
                    ui.end_row();
                });
            });

            card(ui, "Product pictures on documents", Some("Prints each product's picture (Products & services page) beside its line on the PDF. Lines without a picture are unchanged."), |ui| {
                ui.checkbox(&mut info.quote_pictures, "Show pictures on quotes");
                ui.checkbox(&mut info.invoice_pictures, "Show pictures on invoices");
            });

            card(ui, "Overdue reminders", Some("Sent invoices past their due date are marked Overdue automatically. To remind a client, choose Send payment reminder in an overdue invoice's ⋯ menu: it emails them a polite reminder with the invoice attached. Or let the app send them for you:"), |ui| {
                ui.checkbox(&mut info.reminders_enabled, "Send reminders automatically");
                ui.add_space(4.0);
                grid(ui, "biz-reminders", |ui| {
                    ui.label("Remind every");
                    ui.add(egui::DragValue::new(&mut info.reminder_interval_days).range(1..=365).suffix(" days"));
                    ui.end_row();
                    ui.label("At most");
                    ui.add(egui::DragValue::new(&mut info.reminder_max).range(1..=50).suffix(" reminders per invoice"));
                    ui.end_row();
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if self.reminders.is_some() {
                        ui.spinner();
                        ui.label("Sending...");
                    } else {
                        send_reminders = ui.button("Send all due reminders now").clicked();
                        if let Some(r) = &self.reminders_result {
                            ui.label(RichText::new(r).color(theme::MUTED));
                        }
                    }
                });
            });

            card(ui, "Email (SMTP) settings", Some("Your mail server's settings, used to send invoices, quotes, statements and reminders."), |ui| {
                grid(ui, "biz-smtp", |ui| {
                    ui.label("SMTP host");
                    ui.add(TextEdit::singleline(&mut info.smtp_host).desired_width(w).hint_text("smtp.gmail.com"));
                    ui.end_row();
                    ui.label("SMTP port");
                    ui.add(TextEdit::singleline(&mut info.smtp_port).desired_width(90.0).hint_text("587"));
                    ui.end_row();
                    ui.label("Secure connection");
                    let secure = info.smtp_secure.trim() == "true";
                    let label = |s: bool| if s { "Yes (SSL/TLS on port 465)" } else { "No (STARTTLS on port 587)" };
                    egui::ComboBox::from_id_salt("biz-secure").width(w).selected_text(label(secure)).show_ui(ui, |ui| {
                        for s in [false, true] {
                            if ui.selectable_label(secure == s, label(s)).clicked() {
                                info.smtp_secure = s.to_string();
                            }
                        }
                    });
                    ui.end_row();
                    ui.label("From email address");
                    ui.add(TextEdit::singleline(&mut info.smtp_from).desired_width(w).hint_text("noreply@yourbusiness.com"));
                    ui.end_row();
                    ui.label("SMTP username");
                    ui.add(TextEdit::singleline(&mut info.smtp_user).desired_width(w).hint_text("your-email@gmail.com"));
                    ui.end_row();
                    ui.label("SMTP password");
                    ui.add(TextEdit::singleline(&mut info.smtp_password).password(true).desired_width(w).hint_text("App password or SMTP password"));
                    ui.end_row();
                    ui.label("");
                    ui.horizontal(|ui| {
                        if self.smtp_test.is_some() {
                            ui.spinner();
                            ui.label("Testing the connection, please wait...");
                        } else {
                            test_smtp = ui.button("Send a test email").on_hover_text("Sends a test email to the From address, using the settings above").clicked();
                            if let Some((text, ok)) = &self.smtp_result {
                                ui.label(RichText::new(text).color(if *ok { theme::accent() } else { theme::RED }));
                            }
                        }
                    });
                    ui.end_row();
                });
            });

            ui.horizontal(|ui| {
                save |= ui.button(RichText::new("Save business info").font(theme::strong(14.0))).clicked();
                if form.changed() {
                    ui.label(RichText::new("Unsaved changes").color(theme::AMBER));
                }
            });
            ui.add_space(theme::GAP);
        });

        if save {
            let mut info = form.info.clone();
            info.email_templates = Templates::to_json(&form.wording);
            match session.db().write(|tx| business::save(tx, &info)) {
                Ok(()) => {
                    notices.push(notice("Business info saved", false));
                    self.form = None;
                }
                Err(e) => notices.push(notice(e.to_string(), true)),
            }
        }
        if let Some((kind, bytes)) = picture {
            let mut db = session.db();
            let result = match kind {
                uploads::Kind::Logo => uploads::set_logo(&session.dir, &mut db, bytes.as_deref()),
                _ => uploads::set_background(&session.dir, &mut db, bytes.as_deref()),
            };
            drop(db);
            let what = if kind == uploads::Kind::Logo { "Logo" } else { "Background" };
            match result {
                Ok(url) => {
                    notices.push(notice(format!("{what} {}", if url.is_some() { "saved" } else { "removed" }), false));
                    // Only the picture changes: other edits in the form are kept
                    if let Some(form) = &mut self.form {
                        for i in [&mut form.info, &mut form.saved] {
                            if kind == uploads::Kind::Logo {
                                i.logo = url.clone();
                            } else {
                                i.background = url.clone();
                            }
                        }
                    }
                }
                Err(e) => notices.push(notice(e.to_string(), true)),
            }
        }
        if test_smtp {
            self.test_smtp();
        }
        if send_reminders {
            self.send_reminders(session);
        }
    }

    /// Answers from the background: the SMTP test, the reminder run.
    fn poll(&mut self, ui: &Ui) {
        if let Some(rx) = &self.smtp_test {
            match rx.try_recv() {
                Ok(r) => {
                    self.smtp_result = Some(match r {
                        Ok(to) => (format!("Test email sent to {to}"), true),
                        Err(e) => (e, false),
                    });
                    self.smtp_test = None;
                }
                Err(_) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(100)),
            }
        }
        if let Some(rx) = &self.reminders {
            match rx.try_recv() {
                Ok(text) => {
                    self.reminders_result = Some(text);
                    self.reminders = None;
                }
                Err(_) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(100)),
            }
        }
    }

    /// Sends a test email with the settings as typed (saved or not).
    fn test_smtp(&mut self) {
        let Some(form) = &self.form else { return };
        let Some(settings) = SmtpSettings::from_business(&form.info) else {
            self.smtp_result = Some(("Fill in the SMTP host, username and password first".into(), false));
            return;
        };
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(inv_infra::email::send_test(&settings).map_err(|e| e.to_string()));
        });
        self.smtp_result = None;
        self.smtp_test = Some(rx);
    }

    /// "Send all due reminders now" (with the saved settings, as in the original).
    fn send_reminders(&mut self, session: &Session) {
        let (tx, rx) = channel();
        let db = session.shared_db();
        let dir = session.dir.clone();
        std::thread::spawn(move || {
            let mut db = db.lock().unwrap_or_else(|e| e.into_inner());
            let r = inv_infra::mail::run_reminders(&mut db, &dir, false, chrono::Utc::now(), chrono::Local::now().date_naive());
            let text = match r {
                Ok(run) => match run.skipped {
                    Some(why) => format!("{why}. Save your settings first if you've just changed them."),
                    None => {
                        let mut t = format!("{} reminder{} sent", run.sent, if run.sent == 1 { "" } else { "s" });
                        if let Some((_, why)) = run.failed.first() {
                            t += &format!(", {} failed ({why})", run.failed.len());
                        }
                        if run.sent == 0 && run.failed.is_empty() {
                            t += " - nothing is due a reminder right now";
                        }
                        t
                    }
                },
                Err(e) => format!("Could not send reminders: {e}"),
            };
            let _ = tx.send(text);
        });
        self.reminders_result = None;
        self.reminders = Some(rx);
    }
}

/// e.g. "GBP (symbol) - British Pound"
fn currency_label((code, symbol, name): (&str, &str, &str)) -> String {
    format!("{code} ({}) - {name}", symbol.trim())
}

fn card(ui: &mut Ui, title: &str, hint: Option<&str>, contents: impl FnOnce(&mut Ui)) {
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).font(theme::strong(15.0)));
        if let Some(h) = hint {
            ui.label(RichText::new(h).small().color(theme::MUTED));
        }
        ui.add_space(8.0);
        contents(ui);
    });
    ui.add_space(theme::GAP);
}

fn grid(ui: &mut Ui, id: &str, contents: impl FnOnce(&mut Ui)) {
    egui::Grid::new(id).num_columns(2).spacing([16.0, 9.0]).min_col_width(170.0).show(ui, contents);
}

fn muted(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).small().color(theme::MUTED)).wrap());
}

fn image_preview(ui: &mut Ui, session: &Session, url: Option<&str>, size: f32) {
    match url.and_then(|u| super::common::picture_uri(ui.ctx(), &session.dir, u)) {
        Some(uri) => {
            ui.add(egui::Image::new(uri).fit_to_exact_size(egui::vec2(size, size)).corner_radius(4));
        }
        None => {
            ui.label(RichText::new("None").color(theme::MUTED));
        }
    }
}

/// Asks for a PNG or JPG and checks it. None if cancelled or unusable (with a notice).
fn choose(kind: uploads::Kind, notices: &mut Vec<Notice>) -> Option<(uploads::Kind, Option<Vec<u8>>)> {
    let path = rfd::FileDialog::new().set_title("Choose a picture").add_filter("Pictures", &["png", "jpg", "jpeg"]).pick_file()?;
    match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| uploads::prepare(kind, &b).map(|_| b).map_err(|e| e.to_string())) {
        Ok(bytes) => Some((kind, Some(bytes))),
        Err(e) => {
            notices.push(notice(e, true));
            None
        }
    }
}
