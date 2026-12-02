//! Products & services: the price list lines are picked from. The list (with pictures), add/edit
//! (price, unit, your cost, picture), delete, the spreadsheet export and the supplier price
//! check sheet. As in the original's Services tab.

use egui::{RichText, TextEdit, Ui};
use egui_extras::{Column, TableBuilder};
use inv_core::money::format_currency;
use inv_infra::store::services::{self, Service, ServiceInput};
use inv_infra::{documents, reports, uploads};

use super::common::{Answer, Confirm, amount_text, matches, notice, open_pdf, page_header, parse_amount, save_as, search_box};
use crate::session::{Notice, Session};
use crate::theme::{self, icon};
use crate::widgets;

/// Unit suggestions (the original's list).
const UNITS: [&str; 9] = ["each", "hr", "ft", "m", "day", "set", "roll", "box", "visit"];

#[derive(Default)]
pub struct ProductsPage {
    list: Option<(Vec<Service>, String)>,
    search: String,
    form: Option<ProductForm>,
    confirm: Option<Confirm<String>>,
}

struct ProductForm {
    id: Option<String>,
    name: String,
    description: String,
    rate: String,
    unit: String,
    cost: String,
    /// The saved picture (`/uploads/...`), shown until changed.
    current_picture: Option<String>,
    /// A newly chosen picture file, or "remove the saved one".
    new_picture: Option<Vec<u8>>,
    remove_picture: bool,
    error: Option<String>,
}

impl ProductForm {
    fn new() -> Self {
        Self {
            id: None,
            name: String::new(),
            description: String::new(),
            rate: String::new(),
            unit: String::new(),
            cost: String::new(),
            current_picture: None,
            new_picture: None,
            remove_picture: false,
            error: None,
        }
    }

    fn edit(s: &Service) -> Self {
        Self {
            id: Some(s.id.clone()),
            name: s.name.clone(),
            description: s.description.clone(),
            rate: amount_text(s.rate),
            unit: s.unit.clone(),
            cost: s.cost.map(amount_text).unwrap_or_default(),
            current_picture: s.image.clone(),
            ..Self::new()
        }
    }
}

/// An image the egui image loader can show, from an upload reference.
fn picture_uri(session: &Session, url: &str) -> Option<String> {
    session.dir.upload_file(url).filter(|p| p.exists()).map(|p| format!("file://{}", p.display()))
}

impl ProductsPage {
    /// Debug builds only (DN_SHOT): open the Add form.
    #[cfg(debug_assertions)]
    pub fn debug_open_form(&mut self) {
        self.form = Some(ProductForm::new());
    }

    pub fn refresh(&mut self) {
        self.list = None;
    }

    pub fn show(&mut self, ui: &mut Ui, session: &Session, notices: &mut Vec<Notice>) {
        if self.list.is_none() {
            let db = session.db();
            match services::all(db.conn()).and_then(|l| Ok((l, inv_infra::store::business::currency(db.conn())?))) {
                Ok(v) => self.list = Some(v),
                Err(e) => notices.push(notice(format!("Couldn't read the products: {e}"), true)),
            }
        }
        let (all, currency) = self.list.clone().unwrap_or_default();
        let today = chrono::Local::now().date_naive();

        page_header(ui, "Products & services", |ui| {
            if ui.button(widgets::icon_text(icon::ADD, "Add product")).clicked() {
                self.form = Some(ProductForm::new());
            }
            if ui.button("Print price check").on_hover_text("The list with an empty \"New cost\" box per item, to check prices with your supplier").clicked() {
                let pdf = documents::price_check(session.db().conn(), &session.dir, today);
                if let Err(e) = pdf.map_err(|e| e.to_string()).and_then(|p| open_pdf(&p)) {
                    notices.push(notice(e, true));
                }
            }
            if ui.button("Export to Excel").on_hover_text("Save the list as a spreadsheet (CSV)").clicked() {
                match reports::services_export(session.db().conn(), today) {
                    Ok((name, csv)) => match save_as(&name, csv.as_bytes(), "Spreadsheet (CSV)", "csv") {
                        Ok(Some(path)) => notices.push(notice(format!("Saved {}", path.display()), false)),
                        Ok(None) => {}
                        Err(e) => notices.push(notice(e, true)),
                    },
                    Err(e) => notices.push(notice(e.to_string(), true)),
                }
            }
        });
        search_box(ui, &mut self.search, "Search name, description or unit...");
        ui.add_space(8.0);

        if all.is_empty() {
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("No products or services yet").font(theme::strong(15.0)));
                ui.label(RichText::new("Add what you sell. Invoice and quote lines are picked from this list.").color(theme::MUTED));
            });
        } else {
            let shown: Vec<&Service> = all.iter().filter(|s| matches(&self.search, &[&s.name, &s.description, &s.unit])).collect();
            ui.label(RichText::new(format!("{} of {}", shown.len(), all.len())).small().color(theme::FAINT));
            self.table(ui, session, &shown, &currency);
        }

        self.dialogs(ui, session, notices, &currency);
    }

    fn table(&mut self, ui: &mut Ui, session: &Session, shown: &[&Service], currency: &str) {
        let mut edit = None;
        let mut delete = None;
        theme::card_frame().show(ui, |ui| {
            TableBuilder::new(ui)
                .striped(true)
                .column(Column::exact(44.0))
                .column(Column::remainder().at_least(160.0))
                .column(Column::remainder().at_least(180.0))
                .column(Column::auto().at_least(90.0))
                .column(Column::auto().at_least(90.0))
                .column(Column::auto().at_least(60.0))
                .column(Column::exact(130.0))
                .header(26.0, |mut h| {
                    for t in ["", "NAME", "DESCRIPTION", "PRICE", "YOUR COST", "UNIT", ""] {
                        h.col(|ui| {
                            ui.label(RichText::new(t).font(theme::strong(11.0)).color(theme::FAINT));
                        });
                    }
                })
                .body(|body| {
                    body.rows(40.0, shown.len(), |mut row| {
                        let s = shown[row.index()];
                        row.col(|ui| {
                            if let Some(uri) = s.image.as_deref().and_then(|u| picture_uri(session, u)) {
                                ui.add(egui::Image::new(uri).fit_to_exact_size(egui::vec2(32.0, 32.0)).corner_radius(4));
                            }
                        });
                        row.col(|ui| {
                            ui.label(&s.name);
                        });
                        row.col(|ui| {
                            ui.add(egui::Label::new(RichText::new(if s.description.is_empty() { "-" } else { &s.description }).color(theme::MUTED)).truncate());
                        });
                        row.col(|ui| {
                            ui.label(format_currency(s.rate, currency));
                        });
                        row.col(|ui| {
                            ui.label(s.cost.map(|c| format_currency(c, currency)).unwrap_or_else(|| "-".into()));
                        });
                        row.col(|ui| {
                            ui.label(if s.unit.is_empty() { "-" } else { &s.unit });
                        });
                        row.col(|ui| { ui.horizontal(|ui| {
                            if ui.small_button("Edit").clicked() {
                                edit = Some(ProductForm::edit(s));
                            }
                            if ui.small_button(RichText::new("Delete").color(theme::RED)).clicked() {
                                delete = Some(s.id.clone());
                            }
                        }); });
                    });
                });
        });
        if let Some(f) = edit {
            self.form = Some(f);
        }
        if let Some(id) = delete {
            self.confirm = Some(Confirm::new(
                "Delete product",
                "Delete this product or service? Invoices and quotes that use it keep their lines.",
                "Delete",
                true,
                id,
            ));
        }
    }

    fn dialogs(&mut self, ui: &mut Ui, session: &Session, notices: &mut Vec<Notice>, currency: &str) {
        if let Some(form) = &mut self.form {
            match product_form(ui, session, form, currency) {
                FormResult::Open => {}
                FormResult::Cancel => self.form = None,
                FormResult::Save => match save(session, form) {
                    Ok(message) => {
                        notices.push(notice(message, false));
                        self.form = None;
                        self.refresh();
                    }
                    Err(e) => form.error = Some(e),
                },
            }
        }
        if let Some(confirm) = &self.confirm {
            match confirm.show(ui) {
                Answer::Waiting => {}
                Answer::No => self.confirm = None,
                Answer::Yes(id) => {
                    self.confirm = None;
                    match uploads::delete_service(&session.dir, &mut session.db(), &id) {
                        Ok(()) => notices.push(notice("Product deleted", false)),
                        Err(e) => notices.push(notice(e.to_string(), true)),
                    }
                    self.refresh();
                }
            }
        }
    }
}

/// Saves the product, then its picture. Returns the message to show.
fn save(session: &Session, form: &ProductForm) -> Result<String, String> {
    let rate = match parse_amount(&form.rate) {
        Some(r) if r >= 0.0 => r,
        _ => return Err("Enter the price".into()),
    };
    let cost = match form.cost.trim() {
        "" => None,
        t => match parse_amount(t) {
            Some(c) if c >= 0.0 => Some(c),
            _ => return Err("Your cost must be a number (or leave it empty)".into()),
        },
    };
    let input = ServiceInput { name: form.name.trim().into(), description: form.description.trim().into(), rate, unit: form.unit.trim().chars().take(20).collect(), cost };
    let mut db = session.db();
    let saved = db
        .write(|tx| match &form.id {
            Some(id) => services::update(tx, id, &input),
            None => services::create(tx, &input),
        })
        .map_err(|e| e.to_string())?;
    if let Some(bytes) = &form.new_picture {
        uploads::set_service_picture(&session.dir, &mut db, &saved.id, Some(bytes)).map_err(|e| format!("Saved, but the picture wasn't: {e}"))?;
    } else if form.remove_picture {
        uploads::set_service_picture(&session.dir, &mut db, &saved.id, None).map_err(|e| e.to_string())?;
    }
    Ok(if form.id.is_some() { "Product updated".into() } else { "Product added".into() })
}

enum FormResult {
    Open,
    Cancel,
    Save,
}

fn product_form(ui: &mut Ui, session: &Session, form: &mut ProductForm, currency: &str) -> FormResult {
    let mut result = FormResult::Open;
    let modal = egui::Modal::new(egui::Id::unique("product-form")).show(ui.ctx(), |ui| {
        ui.set_width(560.0);
        ui.label(RichText::new(if form.id.is_some() { "Edit product or service" } else { "Add product or service" }).font(theme::strong(18.0)));
        ui.add_space(10.0);
        egui::Grid::new("product-grid").num_columns(2).spacing([12.0, 9.0]).show(ui, |ui| {
            ui.label("Name *");
            ui.add(TextEdit::singleline(&mut form.name).hint_text("e.g. 4K dome camera, Installation labour").desired_width(400.0));
            ui.end_row();
            ui.label("Description");
            ui.add(TextEdit::multiline(&mut form.description).desired_width(400.0).desired_rows(2).hint_text("Optional"));
            ui.end_row();
            ui.label(format!("Price ({currency}) *"));
            ui.add(TextEdit::singleline(&mut form.rate).desired_width(140.0).hint_text("0.00"));
            ui.end_row();
            ui.label("Unit");
            ui.horizontal(|ui| {
                ui.add(TextEdit::singleline(&mut form.unit).desired_width(100.0).hint_text("e.g. each, hr"));
                ui.menu_button("▾", |ui| {
                    for u in UNITS {
                        if ui.button(u).clicked() {
                            form.unit = u.into();
                            ui.close();
                        }
                    }
                });
            });
            ui.end_row();
            ui.label(format!("Your cost ({currency})"));
            ui.vertical(|ui| {
                ui.add(TextEdit::singleline(&mut form.cost).desired_width(140.0).hint_text("0.00"));
                ui.label(RichText::new("What one unit costs you. Only used for profit; never shown to clients.").small().color(theme::FAINT));
            });
            ui.end_row();
            ui.label("Picture");
            ui.horizontal(|ui| {
                let showing = if form.new_picture.is_some() {
                    Some("new".to_string())
                } else if form.remove_picture {
                    None
                } else {
                    form.current_picture.clone()
                };
                match (&form.new_picture, showing.as_deref().and_then(|u| picture_uri(session, u))) {
                    (Some(bytes), _) => {
                        let uri = format!("bytes://new-picture-{}.img", bytes.len());
                        ui.add(egui::Image::from_bytes(uri, bytes.clone()).fit_to_exact_size(egui::vec2(48.0, 48.0)));
                    }
                    (None, Some(uri)) => {
                        ui.add(egui::Image::new(uri).fit_to_exact_size(egui::vec2(48.0, 48.0)));
                    }
                    _ => {
                        ui.label(RichText::new("None").color(theme::MUTED));
                    }
                }
                if ui.button("Choose...").clicked()
                    && let Some(path) = rfd::FileDialog::new().set_title("Choose a picture").add_filter("Pictures", &["png", "jpg", "jpeg"]).pick_file()
                {
                    match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| uploads::prepare(uploads::Kind::ServicePicture, &b).map(|_| b).map_err(|e| e.to_string())) {
                        Ok(bytes) => {
                            form.new_picture = Some(bytes);
                            form.remove_picture = false;
                            form.error = None;
                        }
                        Err(e) => form.error = Some(e),
                    }
                }
                if (form.new_picture.is_some() || (form.current_picture.is_some() && !form.remove_picture)) && ui.button("Remove").clicked() {
                    form.new_picture = None;
                    form.remove_picture = form.current_picture.is_some();
                }
            });
            ui.end_row();
        });
        if let Some(e) = &form.error {
            ui.add_space(6.0);
            ui.label(RichText::new(e).color(theme::RED));
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new("Save").font(theme::strong(14.0))).clicked() {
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
