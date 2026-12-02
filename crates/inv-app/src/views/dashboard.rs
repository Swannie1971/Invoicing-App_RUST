//! Dashboard: the original's figures and charts (shown under its Clients tab): clients,
//! invoices, paid and pending revenue, and how many invoices are in each status.

use egui::{Color32, RichText, Sense, Ui, vec2};
use inv_core::money::format_currency;
use inv_infra::reports::{self, Stats};
use inv_infra::store::{business, invoices};

use super::common::{notice, page_header, stat_card};
use crate::session::{Notice, Session};
use crate::theme;

#[derive(Default)]
pub struct DashboardPage {
    data: Option<(Stats, String)>,
}

impl DashboardPage {
    pub fn refresh(&mut self) {
        self.data = None;
    }

    pub fn show(&mut self, ui: &mut Ui, session: &Session, notices: &mut Vec<Notice>) {
        if self.data.is_none() {
            let today = chrono::Local::now().date_naive();
            let mut db = session.db();
            // The counts are brought up to date first, as the original does
            let _ = db.write(|tx| invoices::mark_overdue(tx, today));
            match reports::stats(db.conn()).and_then(|s| Ok((s, business::get(db.conn())?.currency))) {
                Ok(v) => self.data = Some(v),
                Err(e) => notices.push(notice(format!("Couldn't read the figures: {e}"), true)),
            }
        }
        let Some((s, currency)) = self.data.clone() else { return };

        page_header(ui, "Dashboard", |_| {});
        ui.columns(4, |cols| {
            stat_card(&mut cols[0], "Clients", &s.clients.to_string(), None);
            stat_card(&mut cols[1], "Invoices", &s.invoices.to_string(), None);
            stat_card(&mut cols[2], "Paid revenue", &format_currency(s.received, &currency), Some("All payments received"));
            stat_card(&mut cols[3], "Pending revenue", &format_currency(s.pending, &currency), Some("Still owed on sent invoices"));
        });
        ui.add_space(theme::GAP);
        ui.columns(2, |cols| {
            theme::card_frame().show(&mut cols[0], |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Revenue overview").font(theme::strong(15.0)));
                ui.add_space(12.0);
                let max = s.received.max(s.pending);
                let frac = |v: f64| if max > 0.0 { (v / max) as f32 } else { 0.0 };
                bar(ui, "Paid", &format_currency(s.received, &currency), frac(s.received), theme::accent());
                bar(ui, "Pending", &format_currency(s.pending, &currency), frac(s.pending), theme::AMBER);
            });
            theme::card_frame().show(&mut cols[1], |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Invoices by status").font(theme::strong(15.0)));
                ui.add_space(12.0);
                let max = [s.draft, s.sent, s.paid, s.overdue].into_iter().max().unwrap_or(0);
                let frac = |n: usize| if max > 0 { n as f32 / max as f32 } else { 0.0 };
                bar(ui, "Draft", &s.draft.to_string(), frac(s.draft), theme::FAINT);
                bar(ui, "Sent", &s.sent.to_string(), frac(s.sent), theme::AMBER);
                bar(ui, "Paid", &s.paid.to_string(), frac(s.paid), theme::accent());
                bar(ui, "Overdue", &s.overdue.to_string(), frac(s.overdue), theme::RED);
            });
        });
    }
}

/// One horizontal bar: label, bar, value.
fn bar(ui: &mut Ui, label: &str, value: &str, fraction: f32, color: Color32) {
    ui.horizontal(|ui| {
        ui.add_sized([70.0, 24.0], egui::Label::new(RichText::new(label).color(theme::MUTED)));
        let width = (ui.available_width() - 130.0).max(60.0);
        let (rect, _) = ui.allocate_exact_size(vec2(width, 14.0), Sense::hover());
        ui.painter().rect_filled(rect, 4.0, theme::TRACK);
        if fraction > 0.0 {
            let filled = egui::Rect::from_min_size(rect.min, vec2((rect.width() * fraction).max(4.0), rect.height()));
            ui.painter().rect_filled(filled, 4.0, color);
        }
        ui.label(RichText::new(value).font(theme::strong(14.0)));
    });
    ui.add_space(6.0);
}
