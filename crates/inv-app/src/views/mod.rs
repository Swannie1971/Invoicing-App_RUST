//! The pages. Each gets its own module in phase 4; until then every page shows a placeholder.

use egui::{RichText, Ui};

use crate::app::Nav;
use crate::{theme, widgets};

pub fn placeholder(ui: &mut Ui, nav: Nav, data_dir: &std::path::Path) {
    ui.heading(nav.title());
    ui.add_space(theme::GAP);
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        widgets::section_title(ui, nav.icon(), "Coming soon");
        ui.label(RichText::new("This page is part of the rewrite and isn't built yet.").color(theme::MUTED));
        if nav == Nav::Settings {
            ui.add_space(8.0);
            egui::Grid::new("paths").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                widgets::kv_row(ui, "Data folder", &data_dir.display().to_string());
            });
        }
    });
}
