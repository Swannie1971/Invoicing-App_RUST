//! The line editor shared by invoices, quotes, recurring invoices and credit notes, and the
//! totals under it. Works like the original's form: pick a product (fills in the description,
//! price, unit and cost) or type a custom line; discount lines are a % of the items or a fixed
//! amount; each line has a tax tick; "Show costs" adds a cost column and the profit.
//! Reference: `addItemRow`, `itemLines`, `readItems`, `calculateInvoiceTotal`,
//! `updateProfitSummary` in `public/app.js`.

use egui::{Align, Layout, RichText, TextEdit, Ui};
use inv_core::lines::{Line, auto_tax, check_lines, normalise_items, profit, subtotal};
use inv_core::money::{currency_symbol, format_currency};
use inv_infra::store::services::Service;

use super::common::{amount_text, parse_amount};
use crate::theme;

#[derive(Clone, Debug, PartialEq)]
struct Row {
    id: u64,
    discount: bool,
    /// For discounts: a percentage (else a fixed amount).
    percent: bool,
    service_id: Option<String>,
    description: String,
    quantity: String,
    unit: String,
    /// The price (or, for a discount, the % or amount).
    rate: String,
    cost: String,
    taxable: bool,
}

impl Row {
    fn blank(id: u64) -> Self {
        Row { id, discount: false, percent: true, service_id: None, description: String::new(), quantity: "1".into(), unit: String::new(), rate: String::new(), cost: String::new(), taxable: true }
    }

    /// `isBlankItemRow`: a discount is blank until it has a value; an item until it has a
    /// description or a price.
    fn is_blank(&self) -> bool {
        if self.discount { self.rate.trim().is_empty() } else { self.description.trim().is_empty() && self.rate.trim().is_empty() }
    }

    /// The line as typed (`parseFloat(...) || 0`).
    fn to_line(&self) -> Line {
        let num = |t: &str| parse_amount(t).unwrap_or(0.0);
        if self.discount {
            let value = num(&self.rate);
            let mut l = if self.percent { Line::percent_discount(&self.description, value) } else { Line::fixed_discount(&self.description, value) };
            l.taxable = self.taxable;
            l
        } else {
            Line {
                description: self.description.trim().to_string(),
                quantity: num(&self.quantity),
                rate: num(&self.rate),
                service_id: self.service_id.clone(),
                taxable: self.taxable,
                unit: Some(self.unit.trim().to_string()).filter(|u| !u.is_empty()),
                cost: match self.cost.trim() {
                    "" => None,
                    t => Some(num(t).max(0.0)),
                },
                ..Default::default()
            }
        }
    }
}

pub struct LineEditor {
    rows: Vec<Row>,
    next_id: u64,
    /// For part credit notes: no discounts or costs, and "+ Custom amount".
    simple: bool,
}

impl Default for LineEditor {
    fn default() -> Self {
        Self::new()
    }
}

impl LineEditor {
    /// One empty line to type into.
    pub fn new() -> Self {
        Self { rows: vec![Row::blank(0)], next_id: 1, simple: false }
    }

    /// The editor for part credit notes.
    pub fn simple() -> Self {
        Self { simple: true, ..Self::new() }
    }

    /// Adds a copy of a line (e.g. one of the invoice's, to credit). A lone empty line is
    /// replaced rather than left above it.
    pub fn push_line(&mut self, line: &Line, services: &[Service]) {
        if self.rows.len() == 1 && self.rows[0].is_blank() {
            self.rows.clear();
        }
        let mut added = Self::from_lines(std::slice::from_ref(line), services).rows;
        for r in &mut added {
            r.id = self.take_id();
        }
        self.rows.extend(added);
    }

    /// The lines of a saved document.
    pub fn from_lines(lines: &[Line], services: &[Service]) -> Self {
        let mut ed = Self { rows: Vec::new(), next_id: 0, simple: false };
        for l in lines {
            let mut r = Row::blank(ed.take_id());
            r.description = l.description.clone();
            r.taxable = l.taxable;
            if l.is_discount {
                r.discount = true;
                r.percent = l.discount_percent.is_some();
                // Fixed discounts are saved as a negative amount; the form shows a positive one
                r.rate = match l.discount_percent {
                    Some(p) => inv_core::csv::js_number(p),
                    None => amount_text(l.rate.abs()),
                };
            } else {
                r.quantity = inv_core::csv::js_number(l.quantity);
                r.unit = l.unit.clone().unwrap_or_default();
                r.rate = inv_core::csv::js_number(l.rate);
                r.cost = l.cost.map(inv_core::csv::js_number).unwrap_or_default();
                // Lines saved before products were remembered: match by name
                r.service_id = l.service_id.clone().filter(|id| services.iter().any(|s| &s.id == id)).or_else(|| services.iter().find(|s| s.name == l.description).map(|s| s.id.clone()));
            }
            ed.rows.push(r);
        }
        if ed.rows.is_empty() {
            let id = ed.take_id();
            ed.rows.push(Row::blank(id));
        }
        ed
    }

    fn take_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// The lines with their amounts worked out (blank lines left out), as the form shows them.
    pub fn lines(&self) -> Vec<Line> {
        normalise_items(&self.rows.iter().filter(|r| !r.is_blank()).map(Row::to_line).collect::<Vec<_>>())
    }

    /// The lines to save, after the form's checks (`readItems`).
    pub fn checked(&self) -> Result<Vec<Line>, String> {
        let lines = self.lines();
        check_lines(&lines).map_err(str::to_string)?;
        Ok(lines)
    }

    /// Draws the editor. Returns true if anything changed.
    pub fn show(&mut self, ui: &mut Ui, id: &str, services: &[Service], currency: &str, show_costs: &mut bool) -> bool {
        let before = self.rows.clone();
        let amounts = self.amounts();
        let mut remove = None;
        let mut add_after_enter = false;
        // Fixed column widths, so every line lines up under the headings
        const W: [f32; 9] = [160.0, 260.0, 56.0, 62.0, 90.0, 80.0, 100.0, 34.0, 26.0];
        const H: f32 = 28.0;
        let show = *show_costs && !self.simple;
        let cell = |ui: &mut Ui, w: f32, add: &mut dyn FnMut(&mut Ui)| {
            ui.allocate_ui_with_layout(egui::vec2(w, H), Layout::left_to_right(Align::Center), |ui| {
                ui.set_width(w);
                add(ui)
            });
        };
        ui.horizontal(|ui| {
            for (i, t) in ["PRODUCT", "DESCRIPTION", "QTY", "UNIT", "RATE", "COST", "AMOUNT", "TAX", ""].iter().enumerate() {
                if i == 5 && !show {
                    continue;
                }
                cell(ui, W[i], &mut |ui| {
                    ui.label(RichText::new(*t).font(theme::strong(11.0)).color(theme::FAINT));
                });
            }
        });

        for (i, row) in self.rows.iter_mut().enumerate() {
            let amount = amounts.get(i).copied().flatten();
            ui.horizontal(|ui| {
                if row.discount {
                    cell(ui, W[0], &mut |ui| {
                        egui::ComboBox::from_id_salt((id, row.id, "dtype"))
                            .width(W[0] - 6.0)
                            .selected_text(if row.percent { "Discount (%)" } else { "Discount (amount)" })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut row.percent, true, "Discount (%)");
                                ui.selectable_value(&mut row.percent, false, "Discount (amount)");
                            });
                    });
                    ui.add_sized([W[1], H], TextEdit::singleline(&mut row.description).hint_text("Discount"));
                    let symbol = if row.percent { "%".to_string() } else { currency_symbol(currency).to_string() };
                    cell(ui, W[2], &mut |ui| {
                        ui.label(RichText::new(symbol.as_str()).color(theme::MUTED));
                    });
                    cell(ui, W[3], &mut |_| {});
                    let r = ui.add_sized([W[4], H], TextEdit::singleline(&mut row.rate).hint_text(if row.percent { "10" } else { "0.00" }).align(egui::Align2::RIGHT_CENTER));
                    add_after_enter |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if show {
                        cell(ui, W[5], &mut |_| {});
                    }
                } else {
                    let picked = services.iter().find(|s| Some(&s.id) == row.service_id.as_ref());
                    let label = picked.map(|s| s.name.clone()).unwrap_or_else(|| "Custom item".into());
                    let mut choice = row.service_id.clone();
                    cell(ui, W[0], &mut |ui| {
                        egui::ComboBox::from_id_salt((id, row.id, "svc")).width(W[0] - 6.0).selected_text(label.as_str()).show_ui(ui, |ui| {
                            ui.selectable_value(&mut choice, None, "Custom item");
                            for s in services {
                                ui.selectable_value(&mut choice, Some(s.id.clone()), format!("{} ({})", s.name, format_currency(s.rate, currency)));
                            }
                        });
                    });
                    if choice != row.service_id {
                        // Picking a product fills in its name, price, unit and cost
                        row.service_id = choice;
                        match services.iter().find(|s| Some(&s.id) == row.service_id.as_ref()) {
                            Some(s) => {
                                row.description = s.name.clone();
                                row.rate = inv_core::csv::js_number(s.rate);
                                row.unit = s.unit.clone();
                                row.cost = s.cost.map(inv_core::csv::js_number).unwrap_or_default();
                            }
                            None => row.cost.clear(),
                        }
                    }
                    let d = ui.add_sized([W[1], H], TextEdit::singleline(&mut row.description).hint_text("Description"));
                    let q = ui.add_sized([W[2], H], TextEdit::singleline(&mut row.quantity).align(egui::Align2::RIGHT_CENTER));
                    ui.add_sized([W[3], H], TextEdit::singleline(&mut row.unit).hint_text("unit").char_limit(20));
                    let r = ui.add_sized([W[4], H], TextEdit::singleline(&mut row.rate).hint_text("0.00").align(egui::Align2::RIGHT_CENTER));
                    if show {
                        ui.add_sized([W[5], H], TextEdit::singleline(&mut row.cost).hint_text("cost").align(egui::Align2::RIGHT_CENTER))
                            .on_hover_text("What one unit costs you (never shown to clients)");
                    }
                    // Enter adds a new line
                    add_after_enter |= [d, q, r].iter().any(|x| x.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
                }
                let amount_text = amount.map(|a| format_currency(a, currency)).unwrap_or_default();
                ui.allocate_ui_with_layout(egui::vec2(W[6], H), Layout::right_to_left(Align::Center), |ui| {
                    ui.set_width(W[6]);
                    ui.label(amount_text);
                });
                cell(ui, W[7], &mut |ui| {
                    ui.checkbox(&mut row.taxable, "").on_hover_text("Tax applies to this line");
                });
                if ui.small_button("✕").on_hover_text("Remove line").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            self.rows.remove(i);
            // Always keep one line to type into
            if self.rows.is_empty() {
                let id = self.take_id();
                self.rows.push(Row::blank(id));
            }
        }
        if add_after_enter && !self.rows.last().is_some_and(Row::is_blank) {
            let id = self.take_id();
            self.rows.push(Row::blank(id));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button(if self.simple { "+ Custom amount" } else { "+ Add item" }).clicked() {
                let id = self.take_id();
                self.rows.push(Row::blank(id));
            }
            if self.simple {
                ui.label(RichText::new("Only the lines listed here are credited. Lower the Qty to credit part of a line.").small().color(theme::FAINT));
                return;
            }
            if ui.button("+ Add discount").clicked() {
                let id = self.take_id();
                let mut r = Row::blank(id);
                r.discount = true;
                r.description = "Discount".into();
                self.rows.push(r);
            }
            if ui.button(if *show_costs { "Hide costs" } else { "Show costs" }).clicked() {
                *show_costs = !*show_costs;
            }
            ui.label(RichText::new("Tip: press Enter on a line to add another").small().color(theme::FAINT));
        });
        self.rows != before
    }

    /// Each row's amount (None for a blank row), as the form shows them.
    fn amounts(&self) -> Vec<Option<f64>> {
        let lines = self.lines();
        let mut it = lines.iter();
        self.rows.iter().map(|r| if r.is_blank() { None } else { it.next().map(|l| l.amount) }).collect()
    }
}

/// The totals under the lines: subtotal, tax and total (and, with costs shown, cost and
/// profit). With tax switched on the tax is worked out from the taxed lines; otherwise it's
/// typed in `tax_text`. Returns the tax to save.
pub fn totals(ui: &mut Ui, lines: &[Line], tax_text: &mut String, tax_enabled: bool, tax_rate: f64, tax_name: &str, currency: &str, show_costs: bool) -> f64 {
    let sub = subtotal(lines);
    let tax = if tax_enabled {
        let t = auto_tax(lines, tax_rate);
        *tax_text = amount_text(t);
        t
    } else {
        // As typed (`parseFloat(...) || 0`)
        parse_amount(tax_text).unwrap_or(0.0)
    };
    let row = |ui: &mut Ui, label: &str, value: String, strong: bool| {
        ui.label(RichText::new(label).color(theme::MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let t = RichText::new(value);
            ui.label(if strong { t.font(theme::strong(16.0)) } else { t });
        });
        ui.end_row();
    };
    egui::Grid::new("totals").num_columns(2).spacing([24.0, 6.0]).min_col_width(110.0).show(ui, |ui| {
        row(ui, "Subtotal", format_currency(sub, currency), false);
        if tax_enabled {
            row(ui, &format!("{tax_name} ({}%)", inv_core::csv::js_number(tax_rate)), format_currency(tax, currency), false);
        } else {
            ui.label(RichText::new("Tax").color(theme::MUTED));
            ui.add(TextEdit::singleline(tax_text).desired_width(100.0).align(egui::Align2::RIGHT_CENTER).hint_text("0.00"));
            ui.end_row();
        }
        row(ui, "Total", format_currency(sub + tax, currency), true);
        if show_costs && let Some(p) = profit(lines) {
            row(ui, "Your cost", format_currency(p.cost, currency), false);
            let margin = p.margin.map(|m| format!("{}%", inv_core::csv::js_number(m))).unwrap_or_else(|| "-".into());
            ui.label(RichText::new(format!("Profit ({margin})")).color(theme::MUTED));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(format_currency(p.profit, currency)).color(if p.profit < 0.0 { theme::RED } else { theme::accent() }));
            });
            ui.end_row();
            if p.missing_costs > 0 {
                ui.label("");
                ui.label(RichText::new(format!("{} line{} no cost, so the profit may be lower", p.missing_costs, if p.missing_costs == 1 { " has" } else { "s have" })).small().color(theme::AMBER));
                ui.end_row();
            }
        }
    });
    tax
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(rows: Vec<Row>) -> LineEditor {
        LineEditor { next_id: rows.len() as u64, rows, simple: false }
    }

    fn item(desc: &str, qty: &str, rate: &str) -> Row {
        Row { description: desc.into(), quantity: qty.into(), rate: rate.into(), ..Row::blank(0) }
    }

    #[test]
    fn blank_lines_are_left_out_and_checks_apply() {
        let ed = editor(vec![item("Camera", "2", "100"), Row::blank(1), Row { discount: true, percent: true, rate: "10".into(), description: "Discount".into(), ..Row::blank(2) }]);
        let lines = ed.checked().unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!((lines[0].amount, lines[1].amount), (200.0, -20.0));

        assert_eq!(editor(vec![item("", "1", "50")]).checked(), Err("Each line with a price needs a description".into()));
        assert_eq!(editor(vec![Row::blank(0)]).checked(), Err("Add at least one item".into()));
        let over = editor(vec![item("A", "1", "10"), Row { discount: true, percent: false, rate: "20".into(), ..Row::blank(1) }]);
        assert_eq!(over.checked(), Err("The discounts are more than the items add up to".into()));
    }

    #[test]
    fn saved_lines_round_trip() {
        let saved = normalise_items(&[
            Line { unit: Some("hr".into()), cost: Some(40.0), ..Line::item("Labour", 1.5, 85.0) },
            Line::fixed_discount("Loyalty", 20.0),
            Line::percent_discount("Promo", 5.0),
        ]);
        let ed = LineEditor::from_lines(&saved, &[]);
        assert_eq!(ed.lines(), saved);
        assert_eq!(ed.rows[1].rate, "20.00");
    }
}
