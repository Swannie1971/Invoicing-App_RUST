//! Self-update: the check at startup (and from Settings), and the "Update available" dialog:
//! version, size, what's new, then download -> swap -> restart. Copied from the 7 Days to Die
//! Server Manager; the checks run on plain threads (this app has no async runtime).

use std::sync::{Arc, Mutex};

use egui::{RichText, Ui};
use inv_core::app_update::UpdateInfo;

use crate::theme;
use crate::widgets::spaced;

#[derive(Clone, Default)]
pub struct UpdateState {
    pub checking: bool,
    pub available: Option<UpdateInfo>,
    /// When the last check finished, and whether it found an update (or why it failed).
    pub last_check: Option<(chrono::DateTime<chrono::Local>, Result<bool, String>)>,
    pub downloading: bool,
    pub progress: f32,
    pub status: String,
    /// The swap script is waiting: the app must close now.
    pub ready_to_exit: bool,
}

pub struct Updater {
    state: Arc<Mutex<UpdateState>>,
    ctx: egui::Context,
    /// "Later" hides the dialog until the next launch (or "Show update" in Settings).
    pub dismissed: bool,
}

/// What the dialog asks the app to do.
pub enum Action {
    Nothing,
    /// Install was clicked: back up the data (if unlocked), then call `install`.
    Install,
    /// The swap is ready: close the app.
    Exit,
}

impl Updater {
    pub fn new(ctx: &egui::Context) -> Self {
        Self { state: Arc::default(), ctx: ctx.clone(), dismissed: false }
    }

    pub fn state(&self) -> UpdateState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Debug builds: pretend an update exists (for screenshots).
    #[cfg(debug_assertions)]
    pub fn set_state(&self, s: UpdateState) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = s;
    }

    /// Asks the update site in the background.
    pub fn check(&self) {
        let state = self.state.clone();
        let ctx = self.ctx.clone();
        state.lock().unwrap_or_else(|e| e.into_inner()).checking = true;
        std::thread::spawn(move || {
            let result = inv_infra::self_update::check_detailed(env!("CARGO_PKG_VERSION"));
            {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.checking = false;
                st.last_check = Some((chrono::Local::now(), result.as_ref().map(Option::is_some).map_err(Clone::clone)));
                if let Ok(Some(u)) = result {
                    st.available = Some(u);
                }
            }
            ctx.request_repaint();
        });
    }

    /// Downloads the update and starts the swap; then `ready_to_exit` turns true.
    pub fn install(&self) {
        let Some(update) = self.state().available else { return };
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.downloading {
                return;
            }
            st.downloading = true;
            st.progress = 0.0;
            st.status = format!("Downloading {}...", update.size_display());
        }
        let state = self.state.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let progress_state = state.clone();
            let progress_ctx = ctx.clone();
            let result = inv_infra::self_update::download_and_apply(&update, move |f| {
                progress_state.lock().unwrap_or_else(|e| e.into_inner()).progress = f;
                progress_ctx.request_repaint();
            });
            {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.downloading = false;
                match result {
                    Ok(()) => {
                        st.status = "Installing - the app restarts in a moment.".into();
                        st.ready_to_exit = true;
                    }
                    Err(e) => st.status = format!("Update failed: {e}"),
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn set_status(&self, text: String) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).status = text;
    }
}

/// Shows the dialog while an update is on offer and not dismissed.
pub fn show(ui: &mut Ui, updater: &mut Updater, data_dir: &std::path::Path) -> Action {
    let st = updater.state();
    if st.ready_to_exit {
        return Action::Exit;
    }
    let Some(u) = st.available.clone() else { return Action::Nothing };
    if updater.dismissed {
        return Action::Nothing;
    }
    let current = env!("CARGO_PKG_VERSION");
    let mut action = Action::Nothing;
    let mut later = false;
    egui::Modal::new(egui::Id::unique("app-update")).show(ui.ctx(), |ui| {
        ui.set_width(620.0);
        ui.heading(format!("DN Invoicing {} is available", u.version));
        ui.label(RichText::new(format!("You have {current}. Download size: {}", u.size_display())).color(theme::MUTED));
        ui.add_space(10.0);
        let notes = u.notes_preview();
        if !notes.is_empty() {
            ui.label(RichText::new(spaced("What's new")).font(theme::strong(10.5)).color(theme::FAINT));
            egui::Frame::new().fill(theme::BG).corner_radius(egui::CornerRadius::same(8)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                    ui.add(egui::Label::new(notes).wrap());
                });
            });
            ui.add_space(8.0);
        }
        ui.add(egui::Label::new(RichText::new(
            "The app downloads the new version, replaces itself and restarts. Only the program file is replaced: your invoicing data lives in a separate folder, and a backup of it is made first.",
        ).color(theme::MUTED)).wrap());
        ui.add(egui::Label::new(RichText::new(data_dir.display().to_string()).monospace().color(theme::TEXT)).wrap());
        if ui.small_button("Open folder").clicked() {
            let _ = super::common::open_folder(data_dir);
        }
        ui.add_space(10.0);
        if st.downloading {
            let label = format!("{:.0}%", st.progress * 100.0);
            crate::widgets::progress_bar(ui, st.progress, Some(&label));
        }
        if !st.status.is_empty() {
            let failed = st.status.starts_with("Update failed") || st.status.starts_with("Couldn't");
            ui.add(egui::Label::new(RichText::new(&st.status).color(if failed { theme::RED } else { theme::MUTED })).wrap());
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(!st.downloading, egui::Button::new(RichText::new("Install update").font(theme::strong(14.0))).fill(theme::accent().gamma_multiply(0.35))).clicked() {
                action = Action::Install;
            }
            if ui.button("Manual download").on_hover_text("Download the new exe in your browser instead").clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(&u.download_url));
            }
            if ui.add_enabled(!st.downloading, egui::Button::new("Later")).clicked() {
                later = true;
            }
        });
    });
    // "Later" only closes the prompt; the next launch asks again.
    if later {
        updater.dismissed = true;
    }
    action
}

/// The Updates card in Settings.
pub fn card_contents(ui: &mut Ui, updater: &mut Updater) {
    let st = updater.state();
    if st.checking {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new(concat!("Version ", env!("CARGO_PKG_VERSION"))).font(theme::strong(14.0)));
        if let Some(u) = &st.available {
            if ui.button(RichText::new(format!("Show update {}", u.version)).font(theme::strong(13.5))).clicked() {
                updater.dismissed = false;
            }
        } else if ui.add_enabled(!st.checking, egui::Button::new(if st.checking { "Checking..." } else { "Check for updates" })).clicked() {
            updater.check();
        }
    });
    let (text, color) = match (&st.available, &st.last_check) {
        (Some(u), _) => (format!("Version {} is available.", u.version), theme::accent()),
        (None, Some((t, Ok(_)))) => (format!("Up to date (checked {}).", t.format("%H:%M")), theme::accent()),
        (None, Some((t, Err(e)))) => (format!("Couldn't check at {}: {e}", t.format("%H:%M")), theme::AMBER),
        (None, None) => ("Checked automatically each time DN Invoicing starts.".into(), theme::MUTED),
    };
    ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
}
