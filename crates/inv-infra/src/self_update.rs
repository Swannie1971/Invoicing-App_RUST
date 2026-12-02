//! Self-update from the update website. `release.ps1` publishes the exe and a `latest.json`
//! manifest there (the newest 5 versions are kept; every version is also archived as a GitHub
//! release). The app is one exe, so updating = replacing that file: a small batch script waits
//! for the app to exit, swaps the file (rolling back on failure) and restarts it.
//! Ported from the 7 Days to Die Server Manager; blocking (ureq) instead of async (reqwest),
//! since this app has no async runtime. Everything is best-effort: any failure means "no update".

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use inv_core::app_update::{self as rules, UpdateInfo};
use sha2::{Digest, Sha256};

/// Must match `$publicUrl` + `latest.json` in release.ps1.
pub const MANIFEST_URL: &str = "https://devnode.co.za/dn-invoicing/app/latest.json";

/// HTTPS with the Windows certificate store (as the email code does).
fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .user_agent(concat!("DNInvoicing/", env!("CARGO_PKG_VERSION")))
        .timeout_global(Some(timeout))
        .build()
        .into()
}

/// The newer version to offer (Ok(None) = up to date); Err says why the check failed.
pub fn check_detailed(current: &str) -> Result<Option<UpdateInfo>, String> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut resp = agent(Duration::from_secs(15))
        .get(format!("{MANIFEST_URL}?t={stamp}"))
        .header("Cache-Control", "no-cache")
        .call()
        .map_err(|e| describe(&e))?;
    let text = resp.body_mut().read_to_string().map_err(|e| describe(&e))?;
    let json: serde_json::Value =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| "the update site's latest.json isn't valid".to_string())?;
    Ok(rules::parse_manifest(&json, current))
}

/// An error with its causes (the useful part - e.g. the certificate problem - is inside).
fn describe(e: &ureq::Error) -> String {
    let mut s = match e {
        ureq::Error::StatusCode(code) => format!("the update site answered {code}"),
        other => other.to_string(),
    };
    let mut src = std::error::Error::source(e);
    while let Some(inner) = src {
        s.push_str(": ");
        s.push_str(&inner.to_string());
        src = inner.source();
    }
    s
}

/// The running exe, only when it's a real installed .exe (not `cargo run` from target\debug).
fn current_exe() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?;
    let is_exe = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    let dev_build = p.components().any(|c| c.as_os_str().eq_ignore_ascii_case("debug"));
    (is_exe && p.is_file() && !dev_build).then_some(p)
}

/// Downloads beside the exe (`<exe>.new`), checks size and SHA-256, then starts the swap script.
/// On Ok the caller must close the app straight away (the script waits for it).
pub fn download_and_apply(update: &UpdateInfo, progress: impl Fn(f32)) -> Result<(), String> {
    let exe = current_exe().ok_or("This copy isn't an installed copy of DN Invoicing, so it can't update itself.")?;
    let new_path = PathBuf::from(format!("{}.new", exe.display()));
    if let Err(e) = download(update, &new_path, progress) {
        let _ = std::fs::remove_file(&new_path);
        return Err(e);
    }
    launch_swap(&exe, &new_path)
}

fn download(update: &UpdateInfo, dest: &Path, progress: impl Fn(f32)) -> Result<(), String> {
    let mut resp = agent(Duration::from_secs(600)).get(&update.download_url).call().map_err(|e| describe(&e))?;
    let mut file = std::fs::File::create(dest).map_err(|e| format!("Couldn't save the download: {e}"))?;
    let mut reader = resp.body_mut().as_reader();
    let mut hasher = Sha256::new();
    let mut got: u64 = 0;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("The download stopped: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| format!("Couldn't save the download: {e}"))?;
        hasher.update(&buf[..n]);
        got += n as u64;
        // Never more than the published size: anything longer isn't the release
        if got > update.size {
            return Err("The download is bigger than the published file, so it wasn't installed.".into());
        }
        progress((got as f32 / update.size as f32).min(1.0));
    }
    file.flush().map_err(|e| format!("Couldn't save the download: {e}"))?;
    drop(file);
    // A truncated or altered download must never replace a working install.
    if got != update.size {
        return Err(format!("The download was incomplete ({got} of {} bytes).", update.size));
    }
    let digest = hex(&hasher.finalize());
    if digest != update.sha256 {
        return Err("The downloaded file doesn't match the published fingerprint, so it wasn't installed.".into());
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn launch_swap(exe: &Path, new_exe: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let script = rules::swap_script(std::process::id(), &exe.to_string_lossy(), &new_exe.to_string_lossy());
    if !script.is_ascii() {
        return Err("The app's folder has characters the update script can't handle - download the update manually.".into());
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let path = std::env::temp_dir().join(format!("dninv-update-{}-{stamp}.cmd", std::process::id()));
    std::fs::write(&path, script).map_err(|e| format!("Couldn't write the update helper: {e}"))?;
    std::process::Command::new("cmd.exe")
        .arg("/c")
        .arg(&path)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Couldn't start the update helper: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_powershell_format() {
        // Get-FileHash -Algorithm SHA256 prints upper-case hex; the manifest is lower-cased.
        assert_eq!(hex(&Sha256::digest(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    /// Serves `body` once over plain HTTP on a local port; returns the URL.
    fn serve_once(body: Vec<u8>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        });
        format!("http://127.0.0.1:{port}/DNInvoicing-9.9.9.exe")
    }

    fn update_for(body: &[u8], url: String) -> UpdateInfo {
        UpdateInfo { version: "9.9.9".into(), download_url: url, size: body.len() as u64, sha256: hex(&Sha256::digest(body)), notes: String::new() }
    }

    #[test]
    fn download_checks_size_and_fingerprint() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("DNInvoicing.exe.new");
        let body = b"pretend this is the new exe".repeat(5000);

        // The right file is accepted, with progress up to 100%
        let last = std::cell::Cell::new(0.0f32);
        download(&update_for(&body, serve_once(body.clone())), &dest, |f| last.set(f)).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        assert_eq!(last.get(), 1.0);

        // Altered on the way: refused
        let mut altered = body.clone();
        altered[10] ^= 1;
        let e = download(&update_for(&body, serve_once(altered)), &dest, |_| {}).unwrap_err();
        assert!(e.contains("fingerprint"), "{e}");

        // Cut short: refused
        let e = download(&update_for(&body, serve_once(body[..1000].to_vec())), &dest, |_| {}).unwrap_err();
        assert!(e.contains("incomplete"), "{e}");
    }

    /// Asks the real update site (run by hand: cargo test -p inv-infra live_update_check -- --ignored --nocapture).
    #[test]
    #[ignore]
    fn live_update_check() {
        println!("{:?}", check_detailed("0.0.1"));
    }

    #[test]
    fn manifest_url_matches_release_script() {
        let script = include_str!("../../../release.ps1");
        let public = MANIFEST_URL.strip_suffix("latest.json").unwrap();
        assert!(script.contains(&format!("$publicUrl = '{public}'")), "release.ps1 must publish where the app looks");
    }
}
