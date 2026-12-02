//! Sidebar → Help: searchable topics in four groups, each a card that opens to steps, notes,
//! code and warnings (copied from the 7 Days to Die Server Manager).

use egui::{CornerRadius, RichText, TextEdit, Ui};
use inv_core::help::{Block, Category, TOPICS};

use crate::theme::{self, icon};
use crate::widgets;

#[derive(Default)]
pub struct HelpView {
    search: String,
    open: std::collections::HashSet<&'static str>,
    #[cfg(debug_assertions)]
    debug_seeded: bool,
}

impl HelpView {
    pub fn show(&mut self, ui: &mut Ui) {
        // Debug builds only: DN_HELP_SEARCH=<text> pre-fills the search (screenshots).
        #[cfg(debug_assertions)]
        if !self.debug_seeded {
            self.debug_seeded = true;
            if let Ok(q) = std::env::var("DN_HELP_SEARCH") {
                self.search = q;
            }
        }
        ui.heading("Help");
        ui.label(RichText::new("How to get set up, everyday invoicing, and keeping your data safe.").color(theme::MUTED));
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add(TextEdit::singleline(&mut self.search).hint_text("Search help - try \"deposit\", \"tax\", \"backup\"...").desired_width(420.0));
            if !self.search.is_empty() && ui.button("Clear").clicked() {
                self.search.clear();
            }
            let hits = TOPICS.iter().filter(|t| t.matches(&self.search)).count();
            if !self.search.trim().is_empty() {
                ui.label(RichText::new(format!("{hits} topic(s)")).color(theme::MUTED));
            }
        });
        ui.add_space(theme::GAP);

        let searching = !self.search.trim().is_empty();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let mut any = false;
            for cat in Category::ALL {
                let topics: Vec<_> = TOPICS.iter().filter(|t| t.category == cat && t.matches(&self.search)).collect();
                if topics.is_empty() {
                    continue;
                }
                any = true;
                ui.label(RichText::new(widgets::spaced(cat.title())).font(theme::strong(11.5)).color(theme::accent()));
                ui.add_space(6.0);
                for t in topics {
                    // A search opens every matching topic, so the answer is visible straight away.
                    let open = searching || self.open.contains(t.title);
                    let frame = theme::card_frame().inner_margin(egui::Margin::symmetric(18, 12));
                    frame.show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let header = ui
                            .horizontal(|ui| {
                                ui.label(RichText::new(if open { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT }).font(theme::icon_font(12.0)).color(theme::accent()));
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(t.title).font(theme::strong(15.0)));
                                    ui.label(RichText::new(t.summary).color(theme::MUTED));
                                });
                            })
                            .response
                            .interact(egui::Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if header.clicked() && !searching {
                            if open {
                                self.open.remove(t.title);
                            } else {
                                self.open.insert(t.title);
                            }
                        }
                        if open {
                            ui.add_space(8.0);
                            blocks(ui, t.blocks);
                        }
                    });
                    ui.add_space(8.0);
                }
                ui.add_space(theme::GAP);
            }
            if !any {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(icon::INFO).font(theme::icon_font(28.0)).color(theme::FAINT));
                    ui.label(RichText::new(widgets::spaced("Nothing matches that search")).font(theme::strong(11.5)).color(theme::MUTED));
                });
            }
        });
    }
}

fn blocks(ui: &mut Ui, blocks: &[Block]) {
    let mut step = 0;
    let mut rows_open = false;
    for b in blocks {
        if !matches!(b, Block::Row(..)) && rows_open {
            rows_open = false;
            ui.add_space(4.0);
        }
        match b {
            Block::Text(t) => {
                ui.add(egui::Label::new(RichText::new(*t)).wrap());
                ui.add_space(4.0);
            }
            Block::Step(t) => {
                step += 1;
                ui.horizontal_top(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
                    ui.painter().circle_filled(r.center(), 11.0, theme::accent().gamma_multiply(0.18));
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, step.to_string(), theme::strong(12.0), theme::accent());
                    ui.add(egui::Label::new(RichText::new(*t)).wrap());
                });
                ui.add_space(4.0);
            }
            Block::Code(t) => {
                egui::Frame::new().fill(theme::BG).corner_radius(CornerRadius::same(6)).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(*t).monospace().color(theme::TEXT));
                });
                ui.add_space(4.0);
            }
            Block::Warning(t) => {
                egui::Frame::new()
                    .fill(theme::AMBER.gamma_multiply(0.1))
                    .stroke(egui::Stroke::new(1.0, theme::AMBER.gamma_multiply(0.4)))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_top(|ui| {
                            ui.label(RichText::new("⚠").color(theme::AMBER));
                            ui.add(egui::Label::new(RichText::new(*t).color(theme::AMBER)).wrap());
                        });
                    });
                ui.add_space(4.0);
            }
            Block::Row(a, b) => {
                rows_open = true;
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(egui::vec2(200.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_min_width(200.0);
                        ui.label(RichText::new(*a).monospace().color(theme::accent()));
                    });
                    ui.label(RichText::new("▪").color(theme::FAINT));
                    ui.add(egui::Label::new(RichText::new(*b).color(theme::MUTED)).wrap());
                });
            }
        }
    }
}
