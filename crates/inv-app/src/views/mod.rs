//! The pages. Each gets its own module in phase 4; until then they show a placeholder.

pub mod lock;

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
