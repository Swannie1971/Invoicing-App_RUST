//! An unlocked database and the background jobs that run while it's open:
//!   - overdue marking and automatic reminders: at unlock, then hourly
//!   - recurring invoices (and emailing auto-send ones): at unlock, then once a day
//!   - backups: checked hourly, made when the newest is a day old
//! The jobs report what they did as notices for the screen. Nothing runs while the app is
//! locked: the key isn't in memory then.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use chrono::{Local, Utc};
use inv_infra::db::Database;
use inv_infra::paths::DataDir;
use inv_infra::{backups, mail};
use inv_infra::store::recurring;

/// A message for the notice bar.
#[derive(Clone, Debug)]
pub struct Notice {
    pub text: String,
    pub is_error: bool,
    /// When it was made: green messages go after `AppSettings::notice_seconds`.
    pub at: std::time::Instant,
}

pub struct Session {
    db: Arc<Mutex<Database>>,
    pub dir: DataDir,
    pub username: String,
    stop: Arc<AtomicBool>,
    notices: Receiver<Notice>,
}

impl Session {
    pub fn start(db: Database, dir: DataDir, ctx: egui::Context) -> Self {
        let username = db.username().unwrap_or_default().to_string();
        let db = Arc::new(Mutex::new(db));
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        {
            let (db, dir, stop) = (db.clone(), dir.clone(), stop.clone());
            std::thread::Builder::new()
                .name("jobs".into())
                .spawn(move || run_jobs(db, dir, stop, tx, ctx))
                .expect("could not start the background jobs");
        }
        Session { db, dir, username, stop, notices: rx }
    }

    /// The database, for reading or changing records.
    pub fn db(&self) -> MutexGuard<'_, Database> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The database, for work done on another thread (e.g. sending an email).
    pub fn shared_db(&self) -> Arc<Mutex<Database>> {
        self.db.clone()
    }

    /// New notices from the background jobs.
    pub fn take_notices(&self) -> Vec<Notice> {
        self.notices.try_iter().collect()
    }
}

impl Drop for Session {
    /// Locking: the jobs stop (within a second) and the database is dropped from memory.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

const HOUR: Duration = Duration::from_secs(60 * 60);

fn run_jobs(db: Arc<Mutex<Database>>, dir: DataDir, stop: Arc<AtomicBool>, tx: Sender<Notice>, ctx: egui::Context) {
    let say = |text: String, is_error: bool| {
        let _ = tx.send(Notice { text, is_error, at: std::time::Instant::now() });
        ctx.request_repaint();
    };
    let mut last_hourly: Option<Instant> = None;
    let mut last_recurring_day = None;
    // Give the screen a moment to appear before the first run
    let mut wait = Duration::from_secs(3);
    loop {
        let start = Instant::now();
        while start.elapsed() < wait {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        wait = Duration::from_secs(60);
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let lock = || db.lock().unwrap_or_else(|e| e.into_inner());
        let now = Local::now();
        let today = now.date_naive();

        if last_hourly.is_none_or(|t| t.elapsed() >= HOUR) {
            last_hourly = Some(Instant::now());
            // Overdue marking and automatic reminders
            match mail::run_reminders(&mut lock(), &dir, true, Utc::now(), today) {
                Ok(run) => {
                    if run.sent > 0 {
                        say(format!("{} overdue reminder{} sent", run.sent, if run.sent == 1 { "" } else { "s" }), false);
                    }
                    for (number, why) in run.failed {
                        say(format!("The reminder for {number} wasn't sent: {why}"), true);
                    }
                }
                Err(e) => say(format!("Checking for overdue invoices failed: {e}"), true),
            }
            // Daily backup
            match backups::backup_if_due(&dir, &mut lock(), now) {
                Ok(_) => {}
                Err(e) => say(format!("The automatic backup failed: {e}"), true),
            }
        }

        if last_recurring_day != Some(today) {
            last_recurring_day = Some(today);
            let mut db = lock();
            match db.write(|tx| recurring::run_due(tx, today)) {
                Ok(made) if !made.is_empty() => {
                    say(format!("{} invoice{} made from recurring schedules", made.len(), if made.len() == 1 { "" } else { "s" }), false);
                    for (number, result) in mail::send_auto_recurring(&mut db, &dir, &made) {
                        match result {
                            Ok(sent) => say(format!("{number}: {sent}"), false),
                            Err(why) => say(format!("{number}: {why}"), true),
                        }
                    }
                }
                Ok(_) => {}
                Err(e) => say(format!("Making recurring invoices failed: {e}"), true),
            }
        }
    }
}
