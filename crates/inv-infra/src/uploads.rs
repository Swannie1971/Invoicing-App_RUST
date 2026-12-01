//! Uploaded pictures: the business logo, the full-page document background and product
//! pictures. They're files in the uploads folder, referenced in the database as
//! `/uploads/<file>` (as in the original app). When one is replaced or removed, the old file is
//! deleted once the database has been updated.

use std::path::Path;

use image::ImageFormat;

use crate::db::Database;
use crate::paths::DataDir;
use crate::store::{Result, StoreError, business, refused, services};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Logo,
    Background,
    ServicePicture,
}

impl Kind {
    fn max_bytes(self) -> usize {
        match self {
            Kind::Logo => 2 * 1024 * 1024,
            Kind::Background => 10 * 1024 * 1024,
            Kind::ServicePicture => 5 * 1024 * 1024,
        }
    }

    fn too_big(self) -> &'static str {
        match self {
            Kind::Logo => "The logo must be 2 MB or smaller",
            Kind::Background => "The image must be 10 MB or smaller",
            Kind::ServicePicture => "The picture must be 5 MB or smaller",
        }
    }

    /// Only PNG and JPG can be drawn on the PDFs. (The original accepted any image as a logo,
    /// which then didn't show on documents.)
    fn wrong_type(self) -> &'static str {
        match self {
            Kind::Logo => "The logo must be a PNG or JPG image",
            Kind::Background => "The background must be a PNG or JPG image",
            Kind::ServicePicture => "The picture must be a PNG or JPG image",
        }
    }

    fn file_prefix(self) -> &'static str {
        match self {
            Kind::Logo => "logo",
            Kind::Background => "background",
            Kind::ServicePicture => "service",
        }
    }
}

/// Product pictures are shrunk to fit in this many pixels, as the original's form did.
const PICTURE_MAX: u32 = 600;

/// Checks a picture and makes it ready to store: PNG or JPG, not too big; product pictures are
/// shrunk. Returns the bytes and the file extension.
pub fn prepare(kind: Kind, bytes: &[u8]) -> Result<(Vec<u8>, &'static str)> {
    if bytes.len() > kind.max_bytes() {
        return refused(kind.too_big());
    }
    let format = match image::guess_format(bytes) {
        Ok(f @ (ImageFormat::Png | ImageFormat::Jpeg)) => f,
        _ => return refused(kind.wrong_type()),
    };
    let ext = if format == ImageFormat::Png { "png" } else { "jpg" };
    let picture = image::load_from_memory_with_format(bytes, format).map_err(|_| StoreError::Refused(kind.wrong_type().into()))?;
    if kind == Kind::ServicePicture && picture.width().max(picture.height()) > PICTURE_MAX {
        let small = picture.resize(PICTURE_MAX, PICTURE_MAX, image::imageops::FilterType::Lanczos3);
        let mut out = Vec::new();
        if format == ImageFormat::Png {
            small.write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png).map_err(|e| StoreError::Refused(e.to_string()))?;
        } else {
            let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
            small.to_rgb8().write_with_encoder(encoder).map_err(|e| StoreError::Refused(e.to_string()))?;
        }
        return Ok((out, ext));
    }
    Ok((bytes.to_vec(), ext))
}

/// Writes a new upload and returns its reference (`/uploads/<file>`).
fn write_new(dir: &DataDir, kind: Kind, bytes: &[u8]) -> Result<String> {
    let (data, ext) = prepare(kind, bytes)?;
    std::fs::create_dir_all(dir.uploads())?;
    let ms = chrono::Utc::now().timestamp_millis();
    let mut rnd = [0u8; 4];
    getrandom::fill(&mut rnd).map_err(|e| StoreError::Io(std::io::Error::other(e.to_string())))?;
    let name = format!("{}-{ms}-{}.{ext}", kind.file_prefix(), u32::from_le_bytes(rnd) % 1_000_000_000);
    std::fs::write(dir.uploads().join(&name), data)?;
    Ok(format!("/uploads/{name}"))
}

/// Deletes an uploaded file (if the reference is one and the file is there).
pub fn remove(dir: &DataDir, url: Option<&str>) {
    if let Some(file) = url.and_then(|u| dir.upload_file(u)) {
        let _ = std::fs::remove_file(file);
    }
}

/// An uploaded file's contents (for the PDFs), if it can be read.
pub fn read(dir: &DataDir, url: Option<&str>) -> Option<Vec<u8>> {
    std::fs::read(dir.upload_file(url?)?).ok()
}

/// Stores a new file, points the database at it with `set`, then deletes the file it replaced.
/// If the database change fails, the new file is removed again.
fn replace(dir: &DataDir, db: &mut Database, kind: Kind, bytes: Option<&[u8]>, set: impl FnOnce(&rusqlite::Connection, Option<&str>) -> Result<Option<String>>) -> Result<Option<String>> {
    let new = bytes.map(|b| write_new(dir, kind, b)).transpose()?;
    match db.write(|tx| set(tx, new.as_deref())) {
        Ok(old) => {
            remove(dir, old.as_deref());
            Ok(new)
        }
        Err(e) => {
            remove(dir, new.as_deref());
            Err(e)
        }
    }
}

/// Sets the business logo (None removes it). Returns the new reference.
pub fn set_logo(dir: &DataDir, db: &mut Database, bytes: Option<&[u8]>) -> Result<Option<String>> {
    replace(dir, db, Kind::Logo, bytes, business::set_logo)
}

/// Sets the full-page document background (None removes it).
pub fn set_background(dir: &DataDir, db: &mut Database, bytes: Option<&[u8]>) -> Result<Option<String>> {
    replace(dir, db, Kind::Background, bytes, business::set_background)
}

/// Sets a product's picture (None removes it).
pub fn set_service_picture(dir: &DataDir, db: &mut Database, service_id: &str, bytes: Option<&[u8]>) -> Result<Option<String>> {
    replace(dir, db, Kind::ServicePicture, bytes, |tx, url| services::set_image(tx, service_id, url))
}

/// Deletes a product and its picture file.
pub fn delete_service(dir: &DataDir, db: &mut Database, service_id: &str) -> Result<()> {
    let image = db.write(|tx| services::delete(tx, service_id))?;
    remove(dir, image.as_deref());
    Ok(())
}

/// The uploads the data uses (logo, background, product pictures), as (file name, contents).
/// Missing files are skipped.
pub fn used(dir: &DataDir, conn: &rusqlite::Connection) -> Result<Vec<(String, Vec<u8>)>> {
    let info = business::get(conn)?;
    let mut urls: Vec<String> = [info.logo, info.background].into_iter().flatten().collect();
    urls.extend(services::all(conn)?.into_iter().filter_map(|s| s.image));
    urls.sort();
    urls.dedup();
    Ok(urls
        .iter()
        .filter_map(|u| {
            let file = dir.upload_file(u)?;
            let name = file.file_name()?.to_string_lossy().into_owned();
            Some((name, std::fs::read(&file).ok()?))
        })
        .collect())
}

/// Copies files into the uploads folder, leaving files already there alone. Returns how many
/// were written.
pub fn put_back(dir: &DataDir, files: &[(String, Vec<u8>)]) -> Result<usize> {
    std::fs::create_dir_all(dir.uploads())?;
    let mut written = 0;
    for (name, data) in files {
        let Some(name) = Path::new(name).file_name() else { continue };
        let file = dir.uploads().join(name);
        if !file.exists() {
            std::fs::write(file, data)?;
            written += 1;
        }
    }
    Ok(written)
}
