//! Settings: auto-lock and the data folder, the login, a new recovery key, and backups (back
//! up now, restore). The original's Account Settings and Backups; its light/dark choice isn't
//! carried over (the family apps are dark).

use chrono::Local;
use egui::{RichText, TextEdit, Ui};
use inv_core::dates::format_date;
use inv_infra::backups::{self, BackupInfo, Unlock};
use inv_infra::store::business;
use zeroize::Zeroizing;

use super::common::{Answer, Confirm, notice, open_folder, page_header};
use super::lock::{check_password, show_key};
use crate::session::{Notice, Session};
use crate::settings::AppSettings;
use crate::theme;

/// What the app must do after the page.
pub enum Outcome {
    Nothing,
    /// The data was replaced by a backup: every page reads it again.
    Restored,
    /// The login name changed.
    LoginChanged(String),
}

#[derive(Default)]
struct LoginForm {
    username: String,
    current: Zeroizing<String>,
    password: Zeroizing<String>,
    confirm: Zeroizing<String>,
    error: Option<String>,
}

struct RestoreForm {
    backup: BackupInfo,
    with_key: bool,
    username: String,
    secret: Zeroizing<String>,
    error: Option<String>,
}

#[derive(Default)]
pub struct SettingsPage {
    /// (backups, date format)
    list: Option<(Vec<BackupInfo>, String)>,
    login: LoginForm,
    confirm_key: Option<Confirm<()>>,
    new_key: Option<(Zeroizing<String>, bool)>,
    restore: Option<RestoreForm>,
}

impl SettingsPage {
    /// Debug builds only (DN_SHOT): make a backup and open the Restore dialog for it.
    #[cfg(debug_assertions)]
    pub fn debug_open_restore(&mut self, session: &Session) {
        if let Ok(backup) = backups::create(&session.dir, &mut session.db(), Local::now()) {
            self.restore = Some(RestoreForm { backup, with_key: false, username: session.username.clone(), secret: Zeroizing::new(String::new()), error: None });
        }
    }

    pub fn refresh(&mut self) {
        self.list = None;
    }

    pub fn show(&mut self, ui: &mut Ui, session: &Session, settings: &mut AppSettings, updater: &mut super::app_update::Updater, notices: &mut Vec<Notice>) -> Outcome {
        let mut outcome = Outcome::Nothing;
        if self.list.is_none() {
            let format = business::get(session.db().conn()).map(|b| b.date_format).unwrap_or_else(|_| "YYYY/MM/DD".into());
            self.list = Some((backups::list(&session.dir), format));
        }
        let (list, date_format) = self.list.clone().unwrap_or_default();

        page_header(ui, "Settings", |_| {});
        let mut backup_now = false;
        let mut restore = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            card(ui, "Updates", |ui| super::app_update::card_contents(ui, updater));

            // Appearance
            card(ui, "Appearance", |ui| {
                let mut changed = false;
                egui::Grid::new("appearance").num_columns(2).spacing([16.0, 9.0]).min_col_width(170.0).show(ui, |ui| {
                    ui.label("Accent colour");
                    let current = theme::ACCENTS.iter().find(|(k, _, _)| *k == settings.accent_colour).unwrap_or(&theme::ACCENTS[0]);
                    egui::ComboBox::from_id_salt("hover-colour").width(260.0).selected_text(current.1).show_ui(ui, |ui| {
                        for (key, name, colour) in theme::ACCENTS {
                            ui.horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                                ui.painter().circle_filled(r.center(), 6.0, colour);
                                if ui.selectable_label(settings.accent_colour == key, name).clicked() {
                                    settings.accent_colour = key.to_string();
                                    changed = true;
                                }
                            });
                        }
                    });
                    ui.end_row();
                    ui.label("");
                    ui.label(RichText::new("Used for the menu, highlights and buttons under the mouse. Status colours (Paid, Overdue...) stay as they are.").small().color(theme::MUTED));
                    ui.end_row();
                    ui.label("Messages at the top");
                    ui.horizontal(|ui| {
                        changed |= ui.add(egui::DragValue::new(&mut settings.notice_seconds).range(0..=600).suffix(" seconds")).changed();
                        ui.label(RichText::new("before they go (0 = until you click Dismiss). Error messages always stay until dismissed.").small().color(theme::MUTED));
                    });
                    ui.end_row();
                });
                if changed {
                    theme::set_accent(ui.ctx(), &settings.accent_colour);
                    let _ = settings.save(&session.dir);
                }
            });

            // Security
            card(ui, "Security", |ui| {
                let mut minutes = settings.auto_lock_minutes;
                ui.horizontal(|ui| {
                    ui.label("Lock after");
                    ui.add(egui::DragValue::new(&mut minutes).range(0..=240).suffix(" min"));
                    ui.label(RichText::new("idle (0 = never)").color(theme::MUTED));
                });
                if minutes != settings.auto_lock_minutes {
                    settings.auto_lock_minutes = minutes;
                    let _ = settings.save(&session.dir);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label("Data folder");
                    if ui.small_button("Open").clicked()
                        && let Err(e) = open_folder(&session.dir.root)
                    {
                        notices.push(notice(e, true));
                    }
                });
                ui.add(egui::Label::new(RichText::new(session.dir.root.display().to_string()).monospace().color(theme::MUTED)).wrap());
            });

            // Login
            card(ui, "Login", |ui| {
                let f = &mut self.login;
                ui.label(RichText::new("Change your username or password. Your current password is needed either way. The recovery key keeps working.").small().color(theme::MUTED));
                ui.add_space(6.0);
                egui::Grid::new("login-form").num_columns(2).spacing([16.0, 9.0]).min_col_width(170.0).show(ui, |ui| {
                    ui.label("Current username");
                    ui.label(RichText::new(&session.username).font(theme::strong(14.0)));
                    ui.end_row();
                    ui.label("New username");
                    ui.add(TextEdit::singleline(&mut f.username).desired_width(280.0).hint_text("Leave blank to keep it"));
                    ui.end_row();
                    ui.label("Current password *");
                    ui.add(TextEdit::singleline(&mut *f.current).password(true).desired_width(280.0));
                    ui.end_row();
                    ui.label("New password");
                    ui.add(TextEdit::singleline(&mut *f.password).password(true).desired_width(280.0).hint_text("Leave blank to keep it"));
                    ui.end_row();
                    ui.label("New password again");
                    ui.add(TextEdit::singleline(&mut *f.confirm).password(true).desired_width(280.0));
                    ui.end_row();
                });
                if let Some(e) = &f.error {
                    ui.label(RichText::new(e).color(theme::RED));
                }
                ui.add_space(6.0);
                if ui.button("Update login").clicked() {
                    match change_login(session, f) {
                        Ok(name) => {
                            notices.push(notice("Login updated. Use it the next time you log in.", false));
                            self.login = LoginForm::default();
                            outcome = Outcome::LoginChanged(name);
                        }
                        Err(e) => f.error = Some(e),
                    }
                }
            });

            // Recovery key
            card(ui, "Recovery key", |ui| {
                ui.label(RichText::new("The key that gets you back in if you forget your password. If you've lost it, or think someone else has seen it, make a new one: the old key stops working.").small().color(theme::MUTED));
                ui.add_space(6.0);
                if ui.button("Make a new recovery key").clicked() {
                    self.confirm_key = Some(Confirm::new(
                        "New recovery key",
                        "Your current recovery key will stop working, and the new one is shown once. Make a new one?",
                        "Make a new key",
                        false,
                        (),
                    ));
                }
            });

            // Backups
            card(ui, "Backups", |ui| {
                ui.label(RichText::new("A backup is made automatically once a day, and the newest 14 are kept. Backups are encrypted like your data, and open with the login (or recovery key) in use when they were made.").small().color(theme::MUTED));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    backup_now = ui.button("Back up now").clicked();
                    if ui.button("Open backups folder").clicked()
                        && let Err(e) = open_folder(&session.dir.backups())
                    {
                        notices.push(notice(e, true));
                    }
                });
                ui.add_space(8.0);
                if list.is_empty() {
                    ui.label(RichText::new("No backups yet").color(theme::MUTED));
                } else {
                    egui::Grid::new("backups").num_columns(3).striped(true).spacing([24.0, 6.0]).show(ui, |ui| {
                        for b in &list {
                            ui.label(format!("{} at {}", format_date(b.made.date(), &date_format), b.made.format("%H:%M")));
                            ui.label(RichText::new(size_text(b.size)).color(theme::MUTED));
                            if ui.small_button("Restore...").clicked() {
                                restore = Some(b.clone());
                            }
                            ui.end_row();
                        }
                    });
                }
                ui.add_space(8.0);
                egui::CollapsingHeader::new("Restoring by hand (if the app won't start)").show(ui, |ui| {
                    for (i, step) in [
                        "Close DN Invoicing.",
                        "Open the data folder (shown above) and rename invoicing.dninv to invoicing-old.dninv, just in case.",
                        "Copy the backup from the backups folder into the data folder and rename it to invoicing.dninv.",
                        "Start DN Invoicing and log in with the login from when that backup was made (or your recovery key).",
                    ]
                    .iter()
                    .enumerate()
                    {
                        ui.label(format!("{}. {step}", i + 1));
                    }
                });
            });
        });

        if backup_now {
            let made = backups::create(&session.dir, &mut session.db(), Local::now());
            match made {
                Ok(b) => notices.push(notice(format!("Backup made: {}", b.name), false)),
                Err(e) => notices.push(notice(format!("Couldn't make a backup: {e}"), true)),
            }
            self.refresh();
        }
        if let Some(backup) = restore {
            self.restore = Some(RestoreForm { backup, with_key: false, username: session.username.clone(), secret: Zeroizing::new(String::new()), error: None });
        }

        // Dialogs
        if let Some(c) = &self.confirm_key {
            match c.show(ui) {
                Answer::Waiting => {}
                Answer::No => self.confirm_key = None,
                Answer::Yes(()) => {
                    self.confirm_key = None;
                    match session.db().replace_recovery_key() {
                        Ok(key) => self.new_key = Some((key, false)),
                        Err(e) => notices.push(notice(format!("Couldn't make a new key: {e}"), true)),
                    }
                }
            }
        }
        if let Some((key, saved)) = &mut self.new_key {
            let mut done = false;
            egui::Modal::new(egui::Id::unique("new-recovery-key")).show(ui.ctx(), |ui| {
                ui.set_width(520.0);
                done = show_key(ui, key, saved);
            });
            if done {
                self.new_key = None;
                notices.push(notice("New recovery key made. The old one no longer works.", false));
            }
        }
        if let Some(form) = &mut self.restore {
            let when = format!("{} at {}", format_date(form.backup.made.date(), &date_format), form.backup.made.format("%H:%M"));
            let mut close = false;
            let mut go = false;
            egui::Modal::new(egui::Id::unique("restore-backup")).show(ui.ctx(), |ui| {
                ui.set_width(520.0);
                ui.label(RichText::new("Restore backup").font(theme::strong(18.0)));
                ui.add_space(6.0);
                ui.label(format!("Replace all your data with the backup from {when}?"));
                ui.label(RichText::new("Your data as it is now is backed up first, so you can undo this by restoring that backup. Your login stays as it is now.").small().color(theme::MUTED));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.radio_value(&mut form.with_key, false, "Password");
                    ui.radio_value(&mut form.with_key, true, "Recovery key");
                });
                ui.label(RichText::new(if form.with_key {
                    "The recovery key in use when the backup was made"
                } else {
                    "The login in use when the backup was made (usually your current one)"
                }).small().color(theme::MUTED));
                if !form.with_key {
                    ui.add(TextEdit::singleline(&mut form.username).desired_width(f32::INFINITY).hint_text("Username"));
                }
                let r = ui.add(TextEdit::singleline(&mut *form.secret).password(!form.with_key).desired_width(f32::INFINITY).hint_text(if form.with_key { "Recovery key" } else { "Password" }));
                go |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if let Some(e) = &form.error {
                    ui.label(RichText::new(e).color(theme::RED));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    go |= ui.button(RichText::new("Restore").font(theme::strong(14.0)).color(theme::RED)).clicked();
                    close = ui.button("Cancel").clicked();
                });
            });
            if go {
                let unlock = if form.with_key {
                    Unlock::RecoveryKey(form.secret.as_str())
                } else {
                    Unlock::Login { username: form.username.trim(), password: form.secret.as_str() }
                };
                let result = backups::restore(&session.dir, &mut session.db(), &form.backup.name, unlock, Local::now());
                match result {
                    Ok(r) => {
                        notices.push(notice(
                            format!("Backup from {when} restored. Your data from just before is in backup {} (restore it to undo).", r.safety_backup),
                            false,
                        ));
                        close = true;
                        outcome = Outcome::Restored;
                        self.refresh();
                    }
                    Err(e) => form.error = Some(e.to_string()),
                }
            }
            if close {
                self.restore = None;
            }
        }
        outcome
    }
}

/// Checks the form and changes the login. Returns the login name.
fn change_login(session: &Session, f: &LoginForm) -> Result<String, String> {
    if f.current.is_empty() {
        return Err("Type your current password".into());
    }
    let username = if f.username.trim().is_empty() { session.username.clone() } else { f.username.trim().to_string() };
    let new_password = !f.password.is_empty() || !f.confirm.is_empty();
    if username == session.username && !new_password {
        return Err("Type a new username or a new password".into());
    }
    if new_password {
        check_password(&f.password, &f.confirm)?;
    }
    let mut db = session.db();
    if !db.check_password(&f.current) {
        return Err("The current password is not correct".into());
    }
    let password = if new_password { f.password.as_str() } else { f.current.as_str() };
    db.set_login(&username, password).map_err(|e| format!("Couldn't change the login: {e}"))?;
    Ok(username)
}

fn size_text(bytes: u64) -> String {
    if bytes >= 1024 * 1024 { format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0)) } else { format!("{} KB", bytes.div_ceil(1024)) }
}

fn card(ui: &mut Ui, title: &str, contents: impl FnOnce(&mut Ui)) {
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).font(theme::strong(15.0)));
        ui.add_space(6.0);
        contents(ui);
    });
    ui.add_space(theme::GAP);
}
