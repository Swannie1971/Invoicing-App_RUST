//! Uploaded pictures, backups (encrypted, with the pictures inside) and importing the original
//! app's folder. Everything runs in temporary folders with generated pictures.

use chrono::{Local, TimeZone};
use inv_infra::backups::{self, Unlock};
use inv_infra::db::{Database, Kdf};
use inv_infra::import;
use inv_infra::paths::DataDir;
use inv_infra::store::clients::{self, ClientInput};
use inv_infra::store::services::{self, ServiceInput};
use inv_infra::store::{StoreError, business};
use inv_infra::uploads;

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb([40, 110, 180]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

fn jpg(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb([200, 120, 40]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Jpeg).unwrap();
    out
}

fn setup() -> (tempfile::TempDir, DataDir, Database) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::new(tmp.path().join("DN Invoicing"));
    let (db, _) = Database::create_with_kdf(&dir.database(), "Owner", "pw", Kdf::FAST_FOR_TESTS).unwrap();
    (tmp, dir, db)
}

fn refused<T: std::fmt::Debug>(r: Result<T, StoreError>) -> String {
    match r {
        Err(StoreError::Refused(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn at(h: u32, m: u32, d: u32) -> chrono::DateTime<Local> {
    Local.with_ymd_and_hms(2026, 11, d, h, m, 0).unwrap()
}

#[test]
fn logo_and_background() {
    let (_t, dir, mut db) = setup();
    let first = uploads::set_logo(&dir, &mut db, Some(&png(300, 150))).unwrap().unwrap();
    assert!(first.starts_with("/uploads/logo-") && first.ends_with(".png"));
    assert!(dir.upload_file(&first).unwrap().exists());
    assert_eq!(business::get(db.conn()).unwrap().logo.as_deref(), Some(first.as_str()));

    // Replacing deletes the old file; removing deletes the file and clears it
    let second = uploads::set_logo(&dir, &mut db, Some(&jpg(200, 200))).unwrap().unwrap();
    assert!(second.ends_with(".jpg"));
    assert!(!dir.upload_file(&first).unwrap().exists());
    assert_eq!(uploads::set_logo(&dir, &mut db, None).unwrap(), None);
    assert!(!dir.upload_file(&second).unwrap().exists());
    assert_eq!(business::get(db.conn()).unwrap().logo, None);

    assert_eq!(refused(uploads::set_logo(&dir, &mut db, Some(b"GIF89a....."))), "The logo must be a PNG or JPG image");
    assert_eq!(refused(uploads::set_logo(&dir, &mut db, Some(&vec![0u8; 3 * 1024 * 1024]))), "The logo must be 2 MB or smaller");
    assert_eq!(refused(uploads::set_background(&dir, &mut db, Some(b"not a picture"))), "The background must be a PNG or JPG image");

    let bg = uploads::set_background(&dir, &mut db, Some(&png(1275, 1650))).unwrap().unwrap();
    assert!(bg.starts_with("/uploads/background-"));
    assert_eq!(uploads::read(&dir, Some(&bg)).map(|b| b.len() > 0), Some(true));
}

#[test]
fn product_pictures_are_shrunk() {
    let (_t, dir, mut db) = setup();
    let s = db.write(|tx| services::create(tx, &ServiceInput { name: "Camera".into(), rate: 250.0, ..Default::default() })).unwrap();
    let url = uploads::set_service_picture(&dir, &mut db, &s.id, Some(&png(1200, 800))).unwrap().unwrap();
    let saved = image::open(dir.upload_file(&url).unwrap()).unwrap();
    assert_eq!((saved.width(), saved.height()), (600, 400));
    // Small ones are kept as they are; a JPG stays a JPG
    let url2 = uploads::set_service_picture(&dir, &mut db, &s.id, Some(&jpg(100, 80))).unwrap().unwrap();
    assert!(url2.ends_with(".jpg"));
    assert!(!dir.upload_file(&url).unwrap().exists());
    // Deleting the product deletes its picture
    uploads::delete_service(&dir, &mut db, &s.id).unwrap();
    assert!(!dir.upload_file(&url2).unwrap().exists());
}

#[test]
fn backups_are_encrypted_and_kept_to_14() {
    let (_t, dir, mut db) = setup();
    db.write(|tx| clients::create(tx, &ClientInput { name: "Backed Up Client".into(), email: "b@example.com".into(), ..Default::default() })).unwrap();
    uploads::set_logo(&dir, &mut db, Some(&png(80, 80))).unwrap();

    let b = backups::create(&dir, &mut db, at(9, 15, 1)).unwrap();
    assert_eq!(b.name, "invoicing-2026-11-01_09-15-00.dninv");
    let bytes = std::fs::read(backups::path_of(&dir, &b.name).unwrap()).unwrap();
    assert!(!bytes.windows(16).any(|w| w == b"Backed Up Client"), "backup is readable");
    // Same second: a distinct name
    assert_eq!(backups::create(&dir, &mut db, at(9, 15, 1)).unwrap().name, "invoicing-2026-11-01_09-15-01.dninv");
    assert!(backups::path_of(&dir, "../invoicing.dninv").is_none());

    // Due once a day
    assert!(backups::backup_if_due(&dir, &mut db, at(20, 0, 1)).unwrap().is_none());
    assert!(backups::backup_if_due(&dir, &mut db, at(9, 16, 2)).unwrap().is_some());

    for d in 3..=20 {
        backups::create(&dir, &mut db, at(8, 0, d)).unwrap();
    }
    let all = backups::list(&dir);
    assert_eq!(all.len(), backups::KEEP);
    assert_eq!(all[0].name, "invoicing-2026-11-20_08-00-00.dninv");
}

#[test]
fn restoring_a_backup() {
    let (_t, dir, mut db) = setup();
    let keep = db.write(|tx| clients::create(tx, &ClientInput { name: "Keep".into(), email: "k@example.com".into(), ..Default::default() })).unwrap();
    let logo = uploads::set_logo(&dir, &mut db, Some(&png(80, 80))).unwrap().unwrap();
    let b = backups::create(&dir, &mut db, at(9, 0, 1)).unwrap();

    // Things change after the backup: a client deleted, the logo file lost, the password changed
    db.write(|tx| clients::delete(tx, &keep.id)).unwrap();
    db.write(|tx| clients::create(tx, &ClientInput { name: "Later".into(), email: "l@example.com".into(), ..Default::default() })).unwrap();
    std::fs::remove_file(dir.upload_file(&logo).unwrap()).unwrap();
    db.set_login("Owner", "new password").unwrap();

    assert_eq!(
        refused(backups::restore(&dir, &mut db, &b.name, Unlock::Login { username: "Owner", password: "new password" }, at(10, 0, 1))),
        "That login doesn't open this backup. Use the login (or recovery key) from when it was made."
    );
    let r = backups::restore(&dir, &mut db, &b.name, Unlock::Login { username: "Owner", password: "pw" }, at(10, 0, 1)).unwrap();
    assert_eq!(r.files_restored, 1);
    assert!(dir.upload_file(&logo).unwrap().exists());
    let names: Vec<String> = clients::all(db.conn()).unwrap().into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["Keep"]);
    let packed: i64 = db.conn().query_row("SELECT COUNT(*) FROM sqlite_master WHERE name = 'backup_uploads'", [], |r| r.get(0)).unwrap();
    assert_eq!(packed, 0, "the packed pictures table is removed after restoring");
    drop(db);

    // The login stays the current one, and the safety backup has the data from before
    let mut db = Database::unlock(&dir.database(), "Owner", "new password").unwrap();
    assert_eq!(clients::all(db.conn()).unwrap().len(), 1);
    let undo = backups::restore(&dir, &mut db, &r.safety_backup, Unlock::Login { username: "Owner", password: "new password" }, at(11, 0, 1)).unwrap();
    assert!(!undo.safety_backup.is_empty());
    let names: Vec<String> = clients::all(db.conn()).unwrap().into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["Later"]);
}

/// A made-up original Invoicing App folder: data\invoicing.db and uploads\.
fn old_app_folder(root: &std::path::Path) -> std::path::PathBuf {
    let folder = root.join("InvoicingApp");
    std::fs::create_dir_all(folder.join("uploads")).unwrap();
    let conn = inv_infra::db::open_plain(&folder.join("data").join("invoicing.db")).unwrap();
    conn.execute("INSERT INTO clients (id, name, email) VALUES ('c1', 'Old Client', 'o@example.com')", []).unwrap();
    conn.execute("UPDATE business_info SET logo = '/uploads/logo-1.png'", []).unwrap();
    drop(conn);
    std::fs::write(folder.join("uploads").join("logo-1.png"), png(80, 80)).unwrap();
    folder
}

#[test]
fn importing_the_original_app_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = old_app_folder(tmp.path());
    let before_db = std::fs::read(folder.join("data").join("invoicing.db")).unwrap();

    // Found from the app folder, its data folder or the file itself
    let old = import::find_old_app(&folder).unwrap();
    assert_eq!(import::find_old_app(&folder.join("data")).unwrap(), old);
    assert_eq!(import::find_old_app(&old.database).unwrap(), old);
    assert_eq!(old.uploads.as_deref(), Some(folder.join("uploads").as_path()));
    assert!(import::find_old_app(tmp.path()).is_none());

    let dir = DataDir::new(tmp.path().join("DN Invoicing"));
    let (db, recovery, done) = import::import_with_kdf(&old, &dir, "Owner", "pw", Kdf::FAST_FOR_TESTS).unwrap();
    assert_eq!((done.clients, done.invoices, done.files), (1, 0, 1));
    assert!(!recovery.is_empty());
    let logo = business::get(db.conn()).unwrap().logo.unwrap();
    assert!(uploads::read(&dir, Some(&logo)).is_some());
    // The old app's files are untouched
    assert_eq!(std::fs::read(folder.join("data").join("invoicing.db")).unwrap(), before_db);
    assert!(folder.join("uploads").join("logo-1.png").exists());

    drop(db);
    assert_eq!(refused(import::import_with_kdf(&old, &dir, "Owner", "pw", Kdf::FAST_FOR_TESTS)), "DN Invoicing already has data, so nothing was imported");
}
