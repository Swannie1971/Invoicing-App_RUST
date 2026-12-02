//! Where DN Invoicing keeps its data.

use std::path::{Path, PathBuf};

/// `%APPDATA%\DN Invoicing\`: the database, uploads (logo, background, product pictures) and
/// backups live here. Falls back to a `data` folder next to the exe if %APPDATA% is unknown.
///
/// The `DN_INVOICING_DATA_DIR` environment variable points it somewhere else (for testing, or to
/// keep the data on another drive).
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("DN_INVOICING_DATA_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    match dirs::config_dir() {
        Some(base) => base.join(inv_core::APP_NAME),
        None => std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("data")))
            .unwrap_or_else(|| PathBuf::from("data")),
    }
}

/// The files inside a data folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataDir {
    pub root: PathBuf,
}

impl DataDir {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The usual one, in %APPDATA%.
    pub fn default_location() -> Self {
        Self::new(data_dir())
    }

    /// The encrypted database.
    pub fn database(&self) -> PathBuf {
        self.root.join("invoicing.dninv")
    }

    /// Uploaded logo, background and product pictures (referenced as `/uploads/<file>`).
    pub fn uploads(&self) -> PathBuf {
        self.root.join("uploads")
    }

    pub fn backups(&self) -> PathBuf {
        self.root.join("backups")
    }

    /// The file an `/uploads/<file>` reference points to. Only the file name is used, so a
    /// reference can't point outside the uploads folder.
    pub fn upload_file(&self, url: &str) -> Option<PathBuf> {
        let name = url.strip_prefix("/uploads/")?;
        let name = Path::new(name).file_name()?;
        Some(self.uploads().join(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_dir_ends_with_app_name() {
        assert!(super::data_dir().ends_with("DN Invoicing"));
    }

    #[test]
    fn upload_references_stay_in_the_uploads_folder() {
        let d = DataDir::new("C:/x");
        assert_eq!(d.upload_file("/uploads/logo-1.png"), Some(PathBuf::from("C:/x/uploads/logo-1.png")));
        assert_eq!(d.upload_file("/uploads/../../secret.txt"), Some(PathBuf::from("C:/x/uploads/secret.txt")));
        assert_eq!(d.upload_file("C:/Windows/win.ini"), None);
        assert_eq!(d.upload_file("/uploads/"), None);
    }
}
