//! The app's own settings (not business data, nothing secret), kept as `settings.json` in the
//! data folder so they're readable before the database is unlocked.

use serde::{Deserialize, Serialize};

use inv_infra::paths::DataDir;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppSettings {
    /// Lock after this many idle minutes; 0 = never.
    pub auto_lock_minutes: u32,
    /// The login name last used, to fill in on the lock screen.
    pub last_username: String,
    /// Show the cost column and profit in invoice and quote forms (off by default: a client
    /// may be looking at the screen).
    pub show_costs: bool,
    /// Green messages at the top go after this many seconds; 0 = they stay until dismissed.
    /// Errors always stay until dismissed.
    pub notice_seconds: u32,
    /// The accent colour (a `theme::ACCENTS` key). Read from the old name too.
    #[serde(alias = "hover_colour")]
    pub accent_colour: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self { auto_lock_minutes: 15, last_username: String::new(), show_costs: false, notice_seconds: 15, accent_colour: "emerald".into() }
    }
}

fn file(dir: &DataDir) -> std::path::PathBuf {
    dir.root.join("settings.json")
}

impl AppSettings {
    pub fn load(dir: &DataDir) -> Self {
        std::fs::read_to_string(file(dir)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, dir: &DataDir) -> std::io::Result<()> {
        std::fs::create_dir_all(&dir.root)?;
        std::fs::write(file(dir), serde_json::to_string_pretty(self).unwrap_or_default())
    }
}
