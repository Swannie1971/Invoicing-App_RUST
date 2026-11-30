//! Where DN Invoicing keeps its data.

use std::path::PathBuf;

/// `%APPDATA%\DN Invoicing\`: the database, uploads (logo, background, product pictures) and
/// backups live here. Falls back to a `data` folder next to the exe if %APPDATA% is unknown.
pub fn data_dir() -> PathBuf {
    match dirs::config_dir() {
        Some(base) => base.join(inv_core::APP_NAME),
        None => std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("data")))
            .unwrap_or_else(|| PathBuf::from("data")),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn data_dir_ends_with_app_name() {
        assert!(super::data_dir().ends_with("DN Invoicing"));
    }
}
