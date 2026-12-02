//! The main window: the sidebar on the left and the selected page on the right.
//! Layout copied from the 7D2D Server Manager.

use std::time::{Duration, Instant};

use egui::{Color32, CornerRadius, Margin, RichText, Stroke, Ui, vec2};
use inv_infra::paths::DataDir;

use crate::session::{Notice, Session};
use crate::settings::AppSettings;
use crate::views::lock::{LockResult, LockView};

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
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub const ALL: [Nav; 12] = [
        Nav::Dashboard, Nav::Clients, Nav::Products, Nav::Quotes, Nav::Invoices, Nav::Payments,
        Nav::CreditNotes, Nav::Recurring, Nav::Reports, Nav::Business, Nav::Settings, Nav::Help,
    ];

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

/// Locked (the lock screen) or unlocked (the app, with its database open).
enum Mode {
    Locked(LockView),
    Unlocked(Session),
}

pub struct InvoicingApp {
    pub nav: Nav,
    pub dir: DataDir,
    pub settings: AppSettings,
    mode: Mode,
    /// Messages for the notice bar (from the background jobs and the lock screen).
    notices: Vec<Notice>,
    /// When the user last did anything, for auto-lock.
    last_activity: Instant,
    /// When the app started (for the debug screenshot mode).
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    started: Instant,
}

impl InvoicingApp {
    pub fn new(ctx: &egui::Context) -> Self {
        let dir = DataDir::default_location();
        let settings = AppSettings::load(&dir);
        let mode = Mode::Locked(LockView::first(&dir, &settings.last_username));
        #[cfg_attr(not(debug_assertions), allow(unused_mut))]
        let mut app = Self { nav: Nav::Dashboard, dir, settings, mode, notices: Vec::new(), last_activity: Instant::now(), started: Instant::now() };
        #[cfg(debug_assertions)]
        app.debug_state(ctx);
        let _ = ctx;
        app
    }

    /// Debug builds only: DN_SHOT_STATE picks the screen to show for DN_SHOT screenshots:
    /// welcome, create, login, login-error, recover, key, or main:<page> (e.g. main:settings),
    /// which makes a throwaway database in DN_INVOICING_DATA_DIR.
    #[cfg(debug_assertions)]
    fn debug_state(&mut self, ctx: &egui::Context) {
        let Ok(state) = std::env::var("DN_SHOT_STATE") else { return };
        let (state, page) = state.split_once(':').unwrap_or((state.as_str(), ""));
        let blank = String::new;
        self.mode = match state {
            "welcome" => Mode::Locked(LockView::Welcome { error: None }),
            "create" => Mode::Locked(LockView::CreateLogin { import: None, username: "Owner".into(), password: blank(), confirm: blank(), error: Some("The password must be at least 8 characters".into()) }),
            "login" => Mode::Locked(LockView::Login { username: "Owner".into(), password: blank(), error: None }),
            "login-error" => Mode::Locked(LockView::Login { username: "Owner".into(), password: blank(), error: Some("The username or password is not correct".into()) }),
            "recover" => Mode::Locked(LockView::Recover { key: blank(), password: blank(), confirm: blank(), error: None }),
            "key" => Mode::Locked(LockView::ShowKey { key: zeroize::Zeroizing::new("7KQ2-M9XD-4HPA-W3TB-ZQ8N-6RCV-JY5E-1FGK".into()), saved: false, db: None, summary: None }),
            "main" => {
                let path = self.dir.database();
                let _ = std::fs::remove_file(&path);
                let (db, _) = inv_infra::db::Database::create_with_kdf(&path, "Owner", "password", inv_infra::db::Kdf::FAST_FOR_TESTS).expect("test database");
                self.nav = Nav::ALL.into_iter().find(|n| n.title().eq_ignore_ascii_case(page)).unwrap_or(Nav::Dashboard);
                let nav = self.nav;
                self.unlocked(db, Some("Imported 2 clients, 6 invoices, 1 quote and 3 pictures from the Invoicing App.".into()), ctx);
                self.nav = nav;
                return;
            }
            _ => return,
        };
    }

    /// Debug builds only: DN_SHOT=<file.png> saves a picture of the window once it has settled
    /// (DN_SHOT_WAIT seconds, default 2.5), then exits. Copied from the 7D2D app's SDM_SHOT.
    #[cfg(debug_assertions)]
    fn debug_shot(&self, ctx: &egui::Context) {
        use std::sync::atomic::{AtomicBool, Ordering};
        static REQUESTED: AtomicBool = AtomicBool::new(false);
        let Ok(path) = std::env::var("DN_SHOT") else { return };
        let wait = std::env::var("DN_SHOT_WAIT").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(2.5);
        if self.started.elapsed().as_secs_f64() < wait {
            ctx.request_repaint_after(Duration::from_millis(200));
            return;
        }
        if REQUESTED.swap(true, Ordering::SeqCst) {
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
            let [w, h] = img.size;
            let rgba: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
            let code = match image::save_buffer(&path, &rgba, w as u32, h as u32, image::ExtendedColorType::Rgba8) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("DN_SHOT failed: {e}");
                    1
                }
            };
            std::process::exit(code);
        })));
        ctx.request_repaint();
    }

    /// Closes the database (the background jobs stop) and shows the login screen.
    pub fn lock(&mut self) {
        self.mode = Mode::Locked(LockView::first(&self.dir, &self.settings.last_username));
        self.notices.clear();
    }

    fn unlocked(&mut self, db: inv_infra::db::Database, message: Option<String>, ctx: &egui::Context) {
        if let Some(name) = db.username() {
            self.settings.last_username = name.to_string();
            let _ = self.settings.save(&self.dir);
        }
        self.notices.clear();
        if let Some(text) = message {
            self.notices.push(Notice { text, is_error: false });
        }
        self.nav = Nav::Dashboard;
        self.last_activity = Instant::now();
        self.mode = Mode::Unlocked(Session::start(db, self.dir.clone(), ctx.clone()));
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

        // Who's logged in, and Lock, pinned to the bottom
        let username = match &self.mode {
            Mode::Unlocked(s) => s.username.clone(),
            Mode::Locked(_) => String::new(),
        };
        let mut lock = false;
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.add_space(4.0);
            egui::Frame::new().fill(theme::CARD).corner_radius(CornerRadius::same(8)).inner_margin(Margin::same(10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&username).font(theme::strong(12.5)));
                        let lock_text = match self.settings.auto_lock_minutes {
                            0 => "Auto-lock off".to_string(),
                            m => format!("Locks after {m} min idle"),
                        };
                        ui.label(RichText::new(lock_text).small().color(theme::MUTED));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(egui::Button::new(widgets::icon_text(icon::LOCK, "Lock"))).on_hover_text("Lock DN Invoicing now").clicked() {
                            lock = true;
                        }
                    });
                });
            });
        });
        if lock {
            self.lock();
        }
    }

    fn notice_bar(&mut self, ui: &mut Ui) {
        let mut dismiss = None;
        for (i, n) in self.notices.iter().enumerate() {
            let color = if n.is_error { theme::RED } else { theme::GREEN };
            egui::Frame::new().fill(color.gamma_multiply(0.12)).corner_radius(CornerRadius::same(8)).inner_margin(Margin::same(10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(RichText::new(&n.text).color(color)).wrap());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Dismiss").clicked() {
                            dismiss = Some(i);
                        }
                    });
                });
            });
            ui.add_space(8.0);
        }
        if let Some(i) = dismiss {
            self.notices.remove(i);
        }
    }

    /// Settings page (for now: auto-lock and where the data is; the rest comes later).
    fn settings_page(&mut self, ui: &mut Ui) {
        ui.heading("Settings");
        ui.add_space(theme::GAP);
        theme::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::section_title(ui, icon::LOCK, "Security");
            let mut minutes = self.settings.auto_lock_minutes;
            ui.horizontal(|ui| {
                ui.label("Lock after");
                ui.add(egui::DragValue::new(&mut minutes).range(0..=240).suffix(" min"));
                ui.label(RichText::new("idle (0 = never)").color(theme::MUTED));
            });
            if minutes != self.settings.auto_lock_minutes {
                self.settings.auto_lock_minutes = minutes;
                let _ = self.settings.save(&self.dir);
            }
            ui.add_space(8.0);
            ui.label(RichText::new(widgets::spaced("Data folder")).font(theme::strong(11.0)).color(theme::FAINT));
            ui.add(egui::Label::new(RichText::new(self.dir.root.display().to_string()).monospace()).wrap());
        });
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
        let ctx = ui.ctx().clone();
        #[cfg(debug_assertions)]
        self.debug_shot(&ctx);

        if let Mode::Locked(view) = &mut self.mode {
            let mut unlocked = None;
            egui::CentralPanel::default_margins()
                .frame(egui::Frame::new().fill(theme::BG).inner_margin(Margin::symmetric(28, 22)))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        if let LockResult::Unlocked(db, message) = view.show(ui, &self.dir) {
                            unlocked = Some((db, message));
                        }
                    });
                });
            if let Some((db, message)) = unlocked {
                self.unlocked(db, message, &ctx);
            }
            return;
        }

        // Auto-lock after the chosen idle time
        if ctx.input(|i| !i.events.is_empty() || i.pointer.is_moving()) {
            self.last_activity = Instant::now();
        }
        let minutes = self.settings.auto_lock_minutes;
        if minutes > 0 && self.last_activity.elapsed() >= Duration::from_secs(minutes as u64 * 60) {
            self.lock();
            return;
        }
        ctx.request_repaint_after(Duration::from_secs(5));
        if let Mode::Unlocked(session) = &self.mode {
            self.notices.extend(session.take_notices());
        }

        egui::Panel::left("sidebar")
            .exact_size(250.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(theme::SIDEBAR).inner_margin(Margin::same(14)).stroke(Stroke::new(1.0, theme::BORDER)))
            .show(ui, |ui| self.sidebar(ui));
        if matches!(self.mode, Mode::Locked(_)) {
            return;
        }

        egui::CentralPanel::default_margins()
            .frame(egui::Frame::new().fill(theme::BG).inner_margin(Margin::symmetric(28, 22)))
            .show(ui, |ui| {
                self.notice_bar(ui);
                match self.nav {
                    Nav::Settings => self.settings_page(ui),
                    nav => views::placeholder(ui, nav),
                }
            });
    }
}
