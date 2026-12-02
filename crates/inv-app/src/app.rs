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
    pages: Pages,
    /// Self-update: checked at startup (release builds), offered in a dialog.
    updater: views::app_update::Updater,
    /// The page shown last frame: switching pages re-reads their lists.
    last_nav: Nav,
    /// When the app started (for the debug screenshot mode).
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    started: Instant,
}

impl InvoicingApp {
    pub fn new(ctx: &egui::Context) -> Self {
        let dir = DataDir::default_location();
        let settings = AppSettings::load(&dir);
        theme::set_accent(ctx, &settings.accent_colour);
        // Debug builds only: DN_SHOT_ACCENT=<colour> uses that accent; DN_SHOT_HOVER=1 also draws
        // every button as if the mouse were over it, to see both in a screenshot.
        #[cfg(debug_assertions)]
        if let Ok(key) = std::env::var("DN_SHOT_ACCENT") {
            theme::set_accent(ctx, &key);
            if std::env::var_os("DN_SHOT_HOVER").is_some() {
                ctx.all_styles_mut(|s| s.visuals.widgets.inactive = s.visuals.widgets.hovered);
            }
        }
        let mode = Mode::Locked(LockView::first(&dir, &settings.last_username));
        #[cfg_attr(not(debug_assertions), allow(unused_mut))]
        let mut app = Self {
            nav: Nav::Dashboard,
            dir,
            settings,
            mode,
            notices: Vec::new(),
            last_activity: Instant::now(),
            pages: Pages::default(),
            updater: views::app_update::Updater::new(ctx),
            last_nav: Nav::Dashboard,
            started: Instant::now(),
        };
        // Debug builds never self-update (and don't ask the update site)
        if !cfg!(debug_assertions) {
            app.updater.check();
        }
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
                let (mut db, _) = inv_infra::db::Database::create_with_kdf(&path, "Owner", "password", inv_infra::db::Kdf::FAST_FOR_TESTS).expect("test database");
                debug_seed(&mut db);
                // Pictures, to check they show: the app's own logo as the business logo and a product picture
                let png: &[u8] = include_bytes!("../assets/logo.png");
                let _ = inv_infra::uploads::set_logo(&self.dir, &mut db, Some(png));
                if let Some(first) = inv_infra::store::services::all(db.conn()).ok().and_then(|l| l.into_iter().next()) {
                    let _ = inv_infra::uploads::set_service_picture(&self.dir, &mut db, &first.id, Some(png));
                }
                // "clients+form" opens the page's Add form too
                let (page, form) = page.split_once('+').unwrap_or((page, ""));
                self.nav = Nav::ALL.into_iter().find(|n| n.title().to_lowercase().starts_with(&page.to_lowercase())).unwrap_or(Nav::Dashboard);
                let nav = self.nav;
                self.unlocked(db, Some("Imported 2 clients, 6 invoices, 1 quote and 3 pictures from the Invoicing App.".into()), ctx);
                self.nav = nav;
                if form == "form" {
                    self.pages.clients.debug_open_form();
                    self.pages.products.debug_open_form();
                    if let Mode::Unlocked(s) = &self.mode {
                        self.pages.invoices.debug_open_form(s);
                        self.pages.payments.debug_open_form(s);
                        self.pages.credit_notes.debug_open_form(s);
                        self.pages.quotes.debug_open_form(s);
                        self.pages.recurring.debug_open_form(s);
                    }
                }
                if form == "convert" {
                    if let Mode::Unlocked(s) = &self.mode {
                        self.pages.quotes.debug_open_convert(s);
                    }
                }
                if form == "update" {
                    self.updater.set_state(views::app_update::UpdateState {
                        available: Some(inv_core::app_update::UpdateInfo {
                            version: "0.2.0".into(),
                            download_url: "https://devnode.co.za/dn-invoicing/app/DNInvoicing-0.2.0.exe".into(),
                            size: 9_800_000,
                            sha256: "0".repeat(64),
                            notes: "Quotes can now be duplicated. PDFs are made faster.".into(),
                        }),
                        ..Default::default()
                    });
                }
                if form == "restore" {
                    if let Mode::Unlocked(s) = &self.mode {
                        self.pages.settings.debug_open_restore(s);
                    }
                }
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
        // Nothing of the data is kept: page caches and opened PDFs go too
        self.pages = Pages::default();
        views::common::clear_temp();
    }

    fn unlocked(&mut self, db: inv_infra::db::Database, message: Option<String>, ctx: &egui::Context) {
        if let Some(name) = db.username() {
            self.settings.last_username = name.to_string();
            let _ = self.settings.save(&self.dir);
        }
        self.notices.clear();
        if let Some(text) = message {
            self.notices.push(Notice { text, is_error: false, at: Instant::now() });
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
        // Green messages go by themselves after the chosen time; errors stay until dismissed
        let secs = self.settings.notice_seconds;
        if secs > 0 {
            let keep_for = Duration::from_secs(secs as u64);
            self.notices.retain(|n| n.is_error || n.at.elapsed() < keep_for);
            if let Some(next) = self.notices.iter().filter(|n| !n.is_error).map(|n| keep_for.saturating_sub(n.at.elapsed())).min() {
                ui.ctx().request_repaint_after(next);
            }
        }
        let mut dismiss = None;
        for (i, n) in self.notices.iter().enumerate() {
            let color = if n.is_error { theme::RED } else { theme::accent() };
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
}

/// Sidebar row: icon and text; accent bar and tint when selected.
fn nav_item(ui: &mut Ui, icon: &str, text: &str, selected: bool) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 34.0), egui::Sense::click());
    let fill = if selected {
        theme::accent().gamma_multiply(0.12)
    } else if resp.hovered() {
        theme::CARD_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(7), fill);
    if selected {
        p.rect_filled(egui::Rect::from_min_size(rect.min + vec2(0.0, 8.0), vec2(3.0, 18.0)), CornerRadius::same(2), theme::accent());
    }
    let color = if selected { theme::TEXT } else { Color32::from_rgb(0xC4, 0xC9, 0xD4) };
    p.text(rect.left_center() + vec2(14.0, 0.0), egui::Align2::LEFT_CENTER, icon, theme::icon_font(14.0),
        if selected { theme::accent() } else { theme::MUTED });
    let galley = p.layout(text.to_owned(), egui::FontId::proportional(14.0), color, width - 50.0);
    p.galley(rect.left_center() + vec2(40.0, -galley.size().y / 2.0), galley, color);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Debug builds only: sample clients and products for DN_SHOT screenshots.
#[cfg(debug_assertions)]
fn debug_seed(db: &mut inv_infra::db::Database) {
    use inv_infra::store::{business, clients, services};
    let _ = db.write(|tx| -> inv_infra::store::Result<()> {
        let mut info = business::get(tx)?;
        info.name = "Sample Security Co".into();
        info.currency = "USD".into();
        info.date_format = "MM/DD/YYYY".into();
        business::save(tx, &info)?;
        for (name, email, company, phone) in [
            ("Jordan Example", "jordan@example.org", "Example Holdings LLC", "(555) 010-2030"),
            ("Riley Sample", "riley@sample.net", "", "(555) 010-4455"),
            ("Morgan Test", "morgan@test.example", "Test & Sons", ""),
        ] {
            clients::create(tx, &clients::ClientInput { name: name.into(), email: email.into(), company: company.into(), phone: phone.into(), ..Default::default() })?;
        }
        let old = clients::create(tx, &clients::ClientInput { name: "Old Customer".into(), email: "old@example.com".into(), ..Default::default() })?;
        clients::archive(tx, &old.id)?;
        for (name, desc, rate, unit, cost) in [
            ("4K dome camera", "Night vision, wall-mount bracket included", 249.99, "each", Some(150.0)),
            ("Cat6 outdoor cable", "", 1.85, "ft", Some(0.6)),
            ("Installation labour", "Standard hours", 85.0, "hr", None),
            ("NVR 16-channel", "With 4 TB surveillance drive", 689.0, "each", Some(410.0)),
        ] {
            services::create(tx, &services::ServiceInput { name: name.into(), description: desc.into(), rate, unit: unit.into(), cost })?;
        }
        // Invoices in different states
        use inv_core::invoices::InvoiceStatus;
        use inv_core::lines::Line;
        use inv_infra::store::{invoices, payments};
        let today = chrono::Local::now().date_naive();
        let ago = |d: i64| inv_core::dates::iso(inv_core::dates::add_days(today, -d));
        let all = clients::all(tx)?;
        let jordan = all.iter().find(|c| c.name.starts_with("Jordan")).map(|c| c.id.clone()).unwrap_or_default();
        let riley = all.iter().find(|c| c.name.starts_with("Riley")).map(|c| c.id.clone()).unwrap_or_default();
        let mk = |client: &str, date: String, due: String, lines: Vec<Line>, site: &str, status: InvoiceStatus| -> inv_infra::store::Result<String> {
            let input = invoices::InvoiceInput { client_id: client.into(), date, due_date: due, items: lines, tax: 0.0, site: site.into(), ..Default::default() };
            let inv = invoices::create(tx, &input, today)?;
            if status != InvoiceStatus::Draft {
                invoices::set_status(tx, &inv.id, status)?;
            }
            Ok(inv.id)
        };
        let late = mk(&jordan, ago(45), ago(15), vec![Line::item("4K dome camera", 6.0, 249.99), Line::item("Installation labour", 7.5, 85.0)], "Warehouse B - loading dock", InvoiceStatus::Sent)?;
        payments::create(tx, &payments::PaymentInput { invoice_id: late, amount: 500.0, payment_date: ago(10), ..Default::default() }, today)?;
        let paid = mk(&riley, ago(30), ago(0), vec![Line::item("NVR 16-channel", 1.0, 689.0)], "", InvoiceStatus::Sent)?;
        payments::create(tx, &payments::PaymentInput { invoice_id: paid.clone(), amount: 689.0, payment_date: ago(5), ..Default::default() }, today)?;
        mk(&jordan, ago(2), inv_core::dates::iso(inv_core::dates::add_days(today, 28)), vec![Line::item("Cat6 outdoor cable", 120.0, 1.85)], "", InvoiceStatus::Draft)?;
        mk(&riley, ago(6), inv_core::dates::iso(inv_core::dates::add_days(today, 24)), vec![Line::item("Installation labour", 4.0, 85.0), Line::percent_discount("Loyalty", 10.0)], "Main office", InvoiceStatus::Sent)?;
        // A part credit note, emailed
        let note = inv_infra::store::credit_notes::create(
            tx,
            &inv_infra::store::credit_notes::CreditInput { invoice_id: paid, reason: "Returned unused".into(), items: vec![Line::item("NVR 16-channel", 0.5, 689.0)], date: ago(3), ..Default::default() },
            today,
        )?;
        inv_infra::store::credit_notes::mark_emailed(tx, &note.id)?;
        // Quotes: one sent with a deposit invoiced, one draft past its date, one converted
        use inv_core::quotes::{DepositRequest, QuoteStatus};
        use inv_infra::store::{quotes, recurring};
        let morgan = all.iter().find(|c| c.name.starts_with("Morgan")).map(|c| c.id.clone()).unwrap_or_default();
        let soon = |d: i64| inv_core::dates::iso(inv_core::dates::add_days(today, d));
        let q = |client: &str, date: String, until: String, lines: Vec<Line>| quotes::create(tx, &quotes::QuoteInput { client_id: client.into(), date, valid_until: until, items: lines, ..Default::default() }, today);
        let big = q(&jordan, ago(12), soon(18), vec![Line::item("4K dome camera", 12.0, 249.99), Line::item("NVR 16-channel", 1.0, 689.0), Line::item("Installation labour", 16.0, 85.0)])?;
        quotes::set_status(tx, &big.id, QuoteStatus::Sent)?;
        quotes::convert(tx, &big.id, quotes::Convert::Deposit(DepositRequest::Percent(50.0)), today)?;
        q(&riley, ago(40), ago(10), vec![Line::item("Cat6 outdoor cable", 300.0, 1.85)])?;
        let done = q(&morgan, ago(20), soon(10), vec![Line::item("Installation labour", 3.0, 85.0)])?;
        quotes::convert(tx, &done.id, quotes::Convert::Full, today)?;
        // Recurring: a monthly service fee (emailed automatically) and a paused weekly one
        let r = |client: &str, frequency, start: String, auto_send, lines: Vec<Line>| {
            recurring::create(tx, &recurring::RecurringInput { client_id: client.into(), frequency, interval_count: 1, start_date: start, end_date: String::new(), due_days: 30, auto_send, items: lines, tax: 0.0, notes: String::new(), site: String::new() })
        };
        r(&riley, inv_core::recurring::Frequency::Monthly, soon(5), true, vec![Line::item("Monitoring service", 1.0, 49.0)])?;
        let weekly = r(&jordan, inv_core::recurring::Frequency::Weekly, soon(2), false, vec![Line::item("Installation labour", 2.0, 85.0)])?;
        recurring::toggle(tx, &weekly.id)?;
        invoices::mark_overdue(tx, today)?;
        Ok(())
    });
}

impl Drop for InvoicingApp {
    /// Opened PDFs are removed when the app closes.
    fn drop(&mut self) {
        views::common::clear_temp();
    }
}

impl eframe::App for InvoicingApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(debug_assertions)]
        self.debug_shot(&ctx);

        match views::app_update::show(ui, &mut self.updater, &self.dir.root) {
            views::app_update::Action::Nothing => {}
            views::app_update::Action::Install => {
                // A backup of the data first, in case the new version misbehaves
                let backed_up = match &self.mode {
                    Mode::Unlocked(session) => inv_infra::backups::create(&session.dir, &mut session.db(), chrono::Local::now()).map(|_| ()).map_err(|e| e.to_string()),
                    Mode::Locked(_) => Ok(()),
                };
                match backed_up {
                    Ok(()) => self.updater.install(),
                    Err(e) => self.updater.set_status(format!("Couldn't make a backup first, so the update wasn't installed: {e}")),
                }
            }
            // The swap script waits for this process to exit (the data is already saved)
            views::app_update::Action::Exit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }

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
                let mut renamed = None;
                let Mode::Unlocked(session) = &self.mode else { return };
                // Another page may have changed things: lists are read again on arrival
                if self.nav != self.last_nav {
                    self.last_nav = self.nav;
                    self.pages.refresh();
                }
                match self.nav {
                    Nav::Settings => match self.pages.settings.show(ui, session, &mut self.settings, &mut self.updater, &mut self.notices) {
                        views::settings::Outcome::Nothing => {}
                        views::settings::Outcome::Restored => self.pages = Pages::default(),
                        views::settings::Outcome::LoginChanged(name) => {
                            self.settings.last_username = name.clone();
                            let _ = self.settings.save(&self.dir);
                            renamed = Some(name);
                        }
                    },
                    Nav::Business => self.pages.business.show(ui, session, &mut self.notices),
                    Nav::Help => self.pages.help.show(ui),
                    Nav::Clients => self.pages.clients.show(ui, session, &mut self.notices),
                    Nav::Products => self.pages.products.show(ui, session, &mut self.notices),
                    Nav::Invoices => self.pages.invoices.show(ui, session, &mut self.settings, &mut self.notices),
                    Nav::Payments => self.pages.payments.show(ui, session, &mut self.notices),
                    Nav::CreditNotes => self.pages.credit_notes.show(ui, session, &mut self.notices),
                    Nav::Quotes => self.pages.quotes.show(ui, session, &mut self.settings, &mut self.notices),
                    Nav::Recurring => self.pages.recurring.show(ui, session, &mut self.settings, &mut self.notices),
                    Nav::Dashboard => self.pages.dashboard.show(ui, session, &mut self.notices),
                    Nav::Reports => self.pages.reports.show(ui, session, &mut self.notices),
                }
                match self.pages.invoices.request.take() {
                    Some(views::invoices::Request::IssueCreditNote(id)) => {
                        self.nav = Nav::CreditNotes;
                        self.last_nav = Nav::CreditNotes;
                        self.pages.credit_notes.refresh();
                        self.pages.credit_notes.issue_for(session, &id, &mut self.notices);
                    }
                    None => {}
                }
                if let (Some(name), Mode::Unlocked(session)) = (renamed, &mut self.mode) {
                    session.username = name;
                }
            });
    }
}

/// The pages, each keeping what it has read until it's asked to read again.
#[derive(Default)]
struct Pages {
    dashboard: views::dashboard::DashboardPage,
    clients: views::clients::ClientsPage,
    products: views::products::ProductsPage,
    quotes: views::quotes::QuotesPage,
    invoices: views::invoices::InvoicesPage,
    payments: views::payments::PaymentsPage,
    credit_notes: views::credit_notes::CreditNotesPage,
    recurring: views::recurring::RecurringPage,
    reports: views::reports::ReportsPage,
    business: views::business::BusinessPage,
    settings: views::settings::SettingsPage,
    help: views::help::HelpView,
}

impl Pages {
    /// Lists are read again (another page may have changed things).
    fn refresh(&mut self) {
        self.dashboard.refresh();
        self.clients.refresh();
        self.products.refresh();
        self.quotes.refresh();
        self.invoices.refresh();
        self.payments.refresh();
        self.credit_notes.refresh();
        self.recurring.refresh();
        self.reports.refresh();
        self.business.refresh();
        self.settings.refresh();
    }
}
