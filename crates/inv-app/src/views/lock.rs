//! The screens before the app opens: first-launch setup (start fresh or import the original
//! Invoicing App), logging in, resetting the password with the recovery key, and showing a new
//! recovery key once.

use egui::{Align, Layout, RichText, TextEdit, Ui};
use inv_infra::db::{Database, DbError, VaultError};
use inv_infra::import::{self, OldApp};
use inv_infra::paths::DataDir;
use zeroize::{Zeroize, Zeroizing};

use crate::theme;

const MIN_PASSWORD: usize = 8;

pub enum LockView {
    /// First launch: no database yet.
    Welcome { error: Option<String> },
    /// Choose the login (for a new database, or for the imported one).
    CreateLogin { import: Option<OldApp>, username: String, password: String, confirm: String, error: Option<String> },
    Login { username: String, password: String, error: Option<String> },
    /// Forgot the password: the recovery key and a new password.
    Recover { key: String, password: String, confirm: String, error: Option<String> },
    /// A new recovery key, shown once; the app opens after "I've saved it".
    ShowKey { key: Zeroizing<String>, saved: bool, db: Option<Database>, summary: Option<String> },
}

/// What happened on the lock screen this frame.
pub enum LockResult {
    Stay,
    /// Unlocked (with a message to show, e.g. what was imported).
    Unlocked(Database, Option<String>),
}

impl LockView {
    /// The first screen: log in if there's a database, otherwise first-launch setup.
    pub fn first(dir: &DataDir, last_username: &str) -> Self {
        if Database::exists(&dir.database()) {
            LockView::Login { username: last_username.to_string(), password: String::new(), error: None }
        } else {
            LockView::Welcome { error: None }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, dir: &DataDir) -> LockResult {
        let mut next: Option<LockView> = None;
        let mut result = LockResult::Stay;
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.12).max(20.0));
            ui.add(egui::Image::new(egui::include_image!("../../assets/logo.png")).fit_to_exact_size(egui::vec2(72.0, 72.0)));
            ui.add_space(8.0);
            ui.label(RichText::new(inv_core::APP_NAME).font(theme::strong(26.0)));
            ui.add_space(18.0);
            theme::card_frame().show(ui, |ui| {
                ui.set_width(440.0);
                ui.with_layout(Layout::top_down(Align::Min), |ui| match self {
                    LockView::Welcome { error } => welcome(ui, error, &mut next),
                    LockView::CreateLogin { import, username, password, confirm, error } => {
                        if let Some(r) = create_login(ui, dir, import, username, password, confirm, error, &mut next) {
                            result = r;
                        }
                    }
                    LockView::Login { username, password, error } => {
                        if let Some(db) = login(ui, dir, username, password, error, &mut next) {
                            result = LockResult::Unlocked(db, None);
                        }
                    }
                    LockView::Recover { key, password, confirm, error } => {
                        if let Some(db) = recover(ui, dir, key, password, confirm, error, &mut next) {
                            result = LockResult::Unlocked(db, Some("Your password has been changed".into()));
                        }
                    }
                    LockView::ShowKey { key, saved, db, summary } => {
                        if show_key(ui, key, saved) {
                            if let Some(db) = db.take() {
                                result = LockResult::Unlocked(db, summary.take());
                            }
                        }
                    }
                });
            });
        });
        if let Some(n) = next {
            *self = n;
        }
        result
    }
}

fn error_line(ui: &mut Ui, error: &Option<String>) {
    if let Some(e) = error {
        ui.add_space(6.0);
        ui.label(RichText::new(e).color(theme::RED));
    }
}

fn wide_button(ui: &mut Ui, text: &str) -> bool {
    ui.add_sized([ui.available_width(), 34.0], egui::Button::new(RichText::new(text).font(theme::strong(14.0)))).clicked()
}

fn welcome(ui: &mut Ui, error: &mut Option<String>, next: &mut Option<LockView>) {
    ui.label(RichText::new("Welcome").font(theme::strong(18.0)));
    ui.label(RichText::new("Your invoicing data will be kept encrypted on this PC. Start with a new, empty set of books, or bring your data across from the Invoicing App.").color(theme::MUTED));
    ui.add_space(12.0);
    if wide_button(ui, "Start fresh") {
        *next = Some(LockView::CreateLogin { import: None, username: String::new(), password: String::new(), confirm: String::new(), error: None });
    }
    ui.add_space(6.0);
    if wide_button(ui, "Import from the Invoicing App...") {
        if let Some(folder) = rfd::FileDialog::new().set_title("Choose the Invoicing App's folder (the one with the data folder in it)").pick_folder() {
            match import::find_old_app(&folder) {
                Some(old) => *next = Some(LockView::CreateLogin { import: Some(old), username: String::new(), password: String::new(), confirm: String::new(), error: None }),
                None => *error = Some(format!("No Invoicing App data found in {} (looking for data\\invoicing.db).", folder.display())),
            }
        }
    }
    error_line(ui, error);
}

fn password_rows(ui: &mut Ui, id: &str, password: &mut String, confirm: &mut String) -> bool {
    let mut enter = false;
    egui::Grid::new(id).num_columns(2).spacing([12.0, 9.0]).show(ui, |ui| {
        ui.label("Password");
        ui.add(TextEdit::singleline(password).password(true).desired_width(280.0));
        ui.end_row();
        ui.label("Again");
        let r = ui.add(TextEdit::singleline(confirm).password(true).desired_width(280.0));
        enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.end_row();
    });
    enter
}

pub fn check_password(password: &str, confirm: &str) -> Result<(), String> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(format!("The password must be at least {MIN_PASSWORD} characters"));
    }
    if password != confirm {
        return Err("The two passwords don't match".into());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn create_login(
    ui: &mut Ui,
    dir: &DataDir,
    import: &mut Option<OldApp>,
    username: &mut String,
    password: &mut String,
    confirm: &mut String,
    error: &mut Option<String>,
    next: &mut Option<LockView>,
) -> Option<LockResult> {
    ui.label(RichText::new("Create your login").font(theme::strong(18.0)));
    let intro = match import {
        Some(old) => format!("Importing {}. Choose the login that will open DN Invoicing.", old.database.display()),
        None => "Choose the login that will open DN Invoicing.".to_string(),
    };
    ui.label(RichText::new(intro).color(theme::MUTED));
    ui.label(RichText::new(format!("Use at least {MIN_PASSWORD} characters. A sentence you'll remember works well.")).small().color(theme::FAINT));
    ui.add_space(10.0);
    egui::Grid::new("create-user").num_columns(2).spacing([12.0, 9.0]).show(ui, |ui| {
        ui.label("Username");
        ui.add(TextEdit::singleline(username).desired_width(280.0));
        ui.end_row();
    });
    let enter = password_rows(ui, "create-pw", password, confirm);
    error_line(ui, error);
    ui.add_space(10.0);
    let mut go = enter;
    ui.horizontal(|ui| {
        if ui.button("Back").clicked() {
            *next = Some(LockView::Welcome { error: None });
        }
        go |= ui.button(RichText::new(if import.is_some() { "Import" } else { "Create" }).font(theme::strong(14.0))).clicked();
    });
    if !go {
        return None;
    }
    if username.trim().is_empty() {
        *error = Some("Choose a username".into());
        return None;
    }
    if let Err(e) = check_password(password, confirm) {
        *error = Some(e);
        return None;
    }
    let made = match import {
        Some(old) => import::import(old, dir, username.trim(), password).map(|(db, key, done)| {
            let summary = format!(
                "Imported {} client{}, {} invoice{}, {} quote{} and {} picture{} from the Invoicing App. Its files were left as they were.",
                done.clients, s(done.clients), done.invoices, s(done.invoices), done.quotes, s(done.quotes), done.files, s(done.files as i64)
            );
            (db, key, Some(summary))
        }).map_err(|e| e.to_string()),
        None => Database::create(&dir.database(), username.trim(), password).map(|(db, key)| (db, key, None)).map_err(|e| e.to_string()),
    };
    password.zeroize();
    confirm.zeroize();
    match made {
        Ok((db, key, summary)) => *next = Some(LockView::ShowKey { key, saved: false, db: Some(db), summary }),
        Err(e) => *error = Some(e),
    }
    None
}

fn s(n: i64) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn login(ui: &mut Ui, dir: &DataDir, username: &mut String, password: &mut String, error: &mut Option<String>, next: &mut Option<LockView>) -> Option<Database> {
    ui.label(RichText::new("Log in").font(theme::strong(18.0)));
    ui.add_space(10.0);
    let mut enter = false;
    egui::Grid::new("login").num_columns(2).spacing([12.0, 9.0]).show(ui, |ui| {
        ui.label("Username");
        let u = ui.add(TextEdit::singleline(username).desired_width(280.0));
        ui.end_row();
        ui.label("Password");
        let p = ui.add(TextEdit::singleline(password).password(true).desired_width(280.0));
        // Start in the field that's still empty
        if !u.has_focus() && !p.has_focus() && ui.memory(|m| m.focused().is_none()) {
            if username.is_empty() { u.request_focus() } else { p.request_focus() }
        }
        enter = p.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.end_row();
    });
    error_line(ui, error);
    ui.add_space(10.0);
    let mut go = enter;
    ui.horizontal(|ui| {
        go |= ui.button(RichText::new("Unlock").font(theme::strong(14.0))).clicked();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.link("Forgot your password?").clicked() {
                *next = Some(LockView::Recover { key: String::new(), password: String::new(), confirm: String::new(), error: None });
            }
        });
    });
    if !go {
        return None;
    }
    let result = Database::unlock(&dir.database(), username.trim(), password);
    password.zeroize();
    match result {
        Ok(db) => Some(db),
        Err(DbError::Vault(VaultError::WrongLogin)) => {
            *error = Some("The username or password is not correct".into());
            None
        }
        Err(e) => {
            *error = Some(e.to_string());
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn recover(ui: &mut Ui, dir: &DataDir, key: &mut String, password: &mut String, confirm: &mut String, error: &mut Option<String>, next: &mut Option<LockView>) -> Option<Database> {
    ui.label(RichText::new("Reset your password").font(theme::strong(18.0)));
    ui.label(RichText::new("Type the recovery key you saved when the login was made, then choose a new password.").color(theme::MUTED));
    ui.add_space(10.0);
    egui::Grid::new("recover-key").num_columns(2).spacing([12.0, 9.0]).show(ui, |ui| {
        ui.label("Recovery key");
        ui.add(TextEdit::singleline(key).hint_text("XXXX-XXXX-...").desired_width(280.0).font(egui::TextStyle::Monospace));
        ui.end_row();
    });
    let enter = password_rows(ui, "recover-pw", password, confirm);
    error_line(ui, error);
    ui.add_space(10.0);
    let mut go = enter;
    ui.horizontal(|ui| {
        if ui.button("Back").clicked() {
            *next = Some(LockView::Login { username: String::new(), password: String::new(), error: None });
        }
        go |= ui.button(RichText::new("Reset password").font(theme::strong(14.0))).clicked();
    });
    if !go {
        return None;
    }
    if let Err(e) = check_password(password, confirm) {
        *error = Some(e);
        return None;
    }
    let result = Database::unlock_with_recovery_key(&dir.database(), key).and_then(|mut db| {
        let user = db.username().unwrap_or("Owner").to_string();
        db.set_login(&user, password)?;
        Ok(db)
    });
    password.zeroize();
    confirm.zeroize();
    match result {
        Ok(db) => {
            key.zeroize();
            Some(db)
        }
        Err(DbError::Vault(VaultError::WrongLogin)) => {
            *error = Some("That recovery key doesn't match".into());
            None
        }
        Err(e) => {
            *error = Some(e.to_string());
            None
        }
    }
}

/// Returns true once the user has confirmed and pressed Continue.
pub fn show_key(ui: &mut Ui, key: &Zeroizing<String>, saved: &mut bool) -> bool {
    ui.label(RichText::new("Your recovery key").font(theme::strong(18.0)));
    ui.label(RichText::new("If you ever forget your password, this key is the only way back into your data. Nobody else can recover it, including us. Print it or write it down, and keep it somewhere safe, away from this PC.").color(theme::MUTED));
    ui.add_space(12.0);
    egui::Frame::new().fill(theme::BG).corner_radius(8).inner_margin(14).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(key.as_str()).font(egui::FontId::monospace(17.0)).color(theme::accent()));
        });
    });
    ui.add_space(6.0);
    if ui.button("Copy").clicked() {
        ui.ctx().copy_text(key.to_string());
    }
    ui.add_space(8.0);
    ui.checkbox(saved, "I've saved my recovery key somewhere safe");
    ui.add_space(8.0);
    ui.add_enabled(*saved, egui::Button::new(RichText::new("Continue").font(theme::strong(14.0)))).clicked()
}
