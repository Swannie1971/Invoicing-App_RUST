//! The main window: the sidebar on the left and the selected page on the right.
//! Layout copied from the 7D2D Server Manager.

use egui::{Color32, CornerRadius, Margin, RichText, Stroke, Ui, vec2};

use crate::theme::{self, icon};
use crate::{views, widgets};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Nav {
    Dashboard,
    Clients,
    Products,
    Quotes,
    Invoices,
    Payments,
    CreditNotes,
    Recurring,
    Reports,
    Business,
    Settings,
    Help,
}

impl Nav {
    /// The work pages, in sidebar order.
    pub const WORK: [Nav; 9] = [
        Nav::Dashboard, Nav::Clients, Nav::Products, Nav::Quotes, Nav::Invoices,
        Nav::Payments, Nav::CreditNotes, Nav::Recurring, Nav::Reports,
    ];
    /// The setup pages, below the work pages.
    pub const SETUP: [Nav; 3] = [Nav::Business, Nav::Settings, Nav::Help];

    pub fn title(self) -> &'static str {
        match self {
            Nav::Dashboard => "Dashboard",
            Nav::Clients => "Clients",
            Nav::Products => "Products & services",
            Nav::Quotes => "Quotes",
            Nav::Invoices => "Invoices",
            Nav::Payments => "Payments",
            Nav::CreditNotes => "Credit notes",
            Nav::Recurring => "Recurring",
            Nav::Reports => "Reports",
            Nav::Business => "Business info",
            Nav::Settings => "Settings",
            Nav::Help => "Help",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Nav::Dashboard => icon::DASHBOARD,
            Nav::Clients => icon::CLIENTS,
            Nav::Products => icon::PRODUCTS,
            Nav::Quotes => icon::QUOTES,
            Nav::Invoices => icon::INVOICES,
            Nav::Payments => icon::PAYMENTS,
            Nav::CreditNotes => icon::CREDIT_NOTES,
            Nav::Recurring => icon::RECURRING,
            Nav::Reports => icon::REPORTS,
            Nav::Business => icon::BUSINESS,
            Nav::Settings => icon::SETTINGS,
            Nav::Help => icon::INFO,
        }
    }
}

pub struct InvoicingApp {
    pub nav: Nav,
    /// Where the data will live (shown on the Settings page).
    pub data_dir: std::path::PathBuf,
}

impl InvoicingApp {
    pub fn new() -> Self {
        Self { nav: Nav::Dashboard, data_dir: inv_infra::paths::data_dir() }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add(egui::Image::new(egui::include_image!("../assets/logo.png")).fit_to_exact_size(vec2(34.0, 34.0)));
            ui.vertical(|ui| {
                ui.add_space(1.0);
                ui.label(RichText::new(inv_core::APP_NAME).font(theme::strong(15.5)));
                ui.label(RichText::new(concat!("Invoicing · v", env!("CARGO_PKG_VERSION"))).small().color(theme::MUTED));
            });
        });
        ui.add_space(18.0);

        for nav in Nav::WORK {
            if nav_item(ui, nav.icon(), nav.title(), self.nav == nav).clicked() {
                self.nav = nav;
            }
        }

        ui.add_space(14.0);
        ui.label(RichText::new(widgets::spaced("Setup")).font(theme::strong(11.0)).color(theme::FAINT));
        ui.add_space(4.0);
        for nav in Nav::SETUP {
            if nav_item(ui, nav.icon(), nav.title(), self.nav == nav).clicked() {
                self.nav = nav;
            }
        }
    }
}

/// Sidebar row: icon and text; accent bar and tint when selected.
fn nav_item(ui: &mut Ui, icon: &str, text: &str, selected: bool) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 34.0), egui::Sense::click());
    let fill = if selected {
        theme::ACCENT.gamma_multiply(0.12)
    } else if resp.hovered() {
        theme::CARD_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(7), fill);
    if selected {
        p.rect_filled(egui::Rect::from_min_size(rect.min + vec2(0.0, 8.0), vec2(3.0, 18.0)), CornerRadius::same(2), theme::ACCENT);
    }
    let color = if selected { theme::TEXT } else { Color32::from_rgb(0xC4, 0xC9, 0xD4) };
    p.text(rect.left_center() + vec2(14.0, 0.0), egui::Align2::LEFT_CENTER, icon, theme::icon_font(14.0),
        if selected { theme::ACCENT } else { theme::MUTED });
    let galley = p.layout(text.to_owned(), egui::FontId::proportional(14.0), color, width - 50.0);
    p.galley(rect.left_center() + vec2(40.0, -galley.size().y / 2.0), galley, color);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

impl eframe::App for InvoicingApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        egui::Panel::left("sidebar")
            .exact_size(250.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(theme::SIDEBAR).inner_margin(Margin::same(14)).stroke(Stroke::new(1.0, theme::BORDER)))
            .show(ui, |ui| self.sidebar(ui));

        egui::CentralPanel::default_margins()
            .frame(egui::Frame::new().fill(theme::BG).inner_margin(Margin::symmetric(28, 22)))
            .show(ui, |ui| views::placeholder(ui, self.nav, &self.data_dir));
    }
}
