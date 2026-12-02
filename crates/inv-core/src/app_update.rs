//! Self-update rules: the update manifest (`latest.json` on the update website), version
//! comparison, and the swap script that replaces the running exe. Copied from the 7 Days to Die
//! Server Manager.

use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct UpdateInfo {
    pub version: String,
    pub download_url: String,
    pub size: u64,
    /// Lower-case hex SHA-256 of the exe; the download is rejected if it doesn't match.
    pub sha256: String,
    pub notes: String,
}

impl UpdateInfo {
    pub fn size_display(&self) -> String {
        let mb = self.size as f64 / 1024.0 / 1024.0;
        if mb >= 1.0 { format!("{mb:.1} MB") } else { format!("{:.0} KB", self.size as f64 / 1024.0) }
    }

    /// The first part of the release notes for the dialog.
    pub fn notes_preview(&self) -> String {
        let t = self.notes.trim();
        if t.chars().count() > 1200 { format!("{}…", t.chars().take(1200).collect::<String>()) } else { t.to_string() }
    }
}

/// "v2.1.0" / "2.1" -> comparable parts; None when it isn't a version.
pub fn parse_version(tag: &str) -> Option<Vec<u64>> {
    let t = tag.trim().trim_start_matches(['v', 'V']);
    let parts: Option<Vec<u64>> = t.split('.').map(|p| p.parse().ok()).collect();
    parts.filter(|p| (2..=4).contains(&p.len()))
}

pub fn is_newer(tag: &str, current: &str) -> bool {
    match (parse_version(tag), parse_version(current)) {
        (Some(mut a), Some(mut b)) => {
            let n = a.len().max(b.len());
            a.resize(n, 0);
            b.resize(n, 0);
            a > b
        }
        _ => false,
    }
}

/// `latest.json` -> the update to offer. None when it isn't newer or is incomplete: the exe must
/// be an https URL, and the size and SHA-256 must be present (they guard the swap).
pub fn parse_manifest(json: &Value, current: &str) -> Option<UpdateInfo> {
    let version = json["version"].as_str()?.trim().trim_start_matches(['v', 'V']).to_string();
    if !is_newer(&version, current) {
        return None;
    }
    let url = json["url"].as_str()?.trim().to_string();
    let sha = json["sha256"].as_str()?.trim().to_lowercase();
    let size = json["size"].as_u64()?;
    let valid_sha = sha.len() == 64 && sha.chars().all(|c| c.is_ascii_hexdigit());
    if !url.starts_with("https://") || !valid_sha || size == 0 {
        return None;
    }
    Some(UpdateInfo { version, download_url: url, size, sha256: sha, notes: json["notes"].as_str().unwrap_or_default().to_string() })
}

/// Batch script that waits for `pid` to exit, swaps `new_exe` over `current_exe` (keeping a .bak
/// and rolling back if the move fails), restarts the app and deletes itself. ASCII only.
pub fn swap_script(pid: u32, current_exe: &str, new_exe: &str) -> String {
    let bak = format!("{current_exe}.bak");
    [
        "@echo off".to_string(),
        "setlocal".to_string(),
        "for /l %%i in (1,1,60) do (".to_string(),
        format!("  tasklist /fi \"PID eq {pid}\" 2>nul | find \"{pid}\" >nul || goto :swap"),
        "  timeout /t 1 /nobreak >nul".to_string(),
        ")".to_string(),
        ":swap".to_string(),
        format!("if exist \"{bak}\" del /f /q \"{bak}\""),
        format!("move /y \"{current_exe}\" \"{bak}\" >nul 2>&1"),
        format!("move /y \"{new_exe}\" \"{current_exe}\" >nul 2>&1"),
        "if errorlevel 1 (".to_string(),
        format!("  move /y \"{bak}\" \"{current_exe}\" >nul 2>&1"),
        ")".to_string(),
        format!("if exist \"{bak}\" del /f /q \"{bak}\""),
        format!("start \"\" \"{current_exe}\""),
        "(goto) 2>nul & del \"%~f0\"".to_string(),
    ]
    .join("\r\n")
        + "\r\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SHA: &str = "a3f1c0d2e4b5a6978877665544332211a3f1c0d2e4b5a6978877665544332211";

    #[test]
    fn versions() {
        assert!(is_newer("v2.0.1", "2.0.0"));
        assert!(is_newer("2.1", "2.0.9"));
        assert!(!is_newer("v2.0.0", "2.0.0"));
        assert!(!is_newer("v1.5.0", "2.0.0"));
        assert!(!is_newer("latest", "2.0.0"));
    }

    #[test]
    fn manifest() {
        let m = json!({"version": "2.1.0", "url": "https://devnode.co.za/dn-invoicing/app/DNInvoicing-2.1.0.exe",
                        "size": 12_000_000, "sha256": SHA.to_uppercase(), "notes": "Fixes"});
        let u = parse_manifest(&m, "2.0.0").unwrap();
        assert_eq!(u.sha256, SHA);
        assert_eq!(u.size_display(), "11.4 MB");
        assert!(parse_manifest(&m, "2.1.0").is_none(), "not newer");
        let mut http = m.clone();
        http["url"] = json!("http://example.com/x.exe");
        assert!(parse_manifest(&http, "2.0.0").is_none(), "https only");
        let mut no_sha = m.clone();
        no_sha["sha256"] = json!("abc");
        assert!(parse_manifest(&no_sha, "2.0.0").is_none(), "fingerprint required");
    }

    #[test]
    fn script_is_ascii_and_rolls_back() {
        let s = swap_script(1234, r"C:\Apps\DNInvoicing.exe", r"C:\Apps\DNInvoicing.exe.new");
        assert!(s.is_ascii());
        assert!(s.contains("PID eq 1234"));
        assert!(s.contains(r#"move /y "C:\Apps\DNInvoicing.exe.bak" "C:\Apps\DNInvoicing.exe""#));
    }
}
