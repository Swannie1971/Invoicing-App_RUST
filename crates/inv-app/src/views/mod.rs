//! The pages. Each gets its own module in phase 4; until then they show a placeholder.

pub mod business;
pub mod clients;
pub mod common;
pub mod credit_notes;
pub mod dashboard;
pub mod invoices;
pub mod lines;
pub mod lock;
pub mod payments;
pub mod products;
pub mod quotes;
pub mod recurring;
pub mod reports;
pub mod settings;

use egui::{RichText, Ui};

use crate::app::Nav;
use crate::{theme, widgets};

pub fn placeholder(ui: &mut Ui, nav: Nav) {
    ui.heading(nav.title());
    ui.add_space(theme::GAP);
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        widgets::section_title(ui, nav.icon(), "Coming soon");
        ui.label(RichText::new("This page is part of the rewrite and isn't built yet.").color(theme::MUTED));
    });
}
