//! Business info: the one row of settings (name, contact details, tax, currency, numbering,
//! defaults, email settings, reminders, document options).

use inv_core::dates::DATE_FORMATS;
use inv_core::money::{DEFAULT_CURRENCY, is_supported_currency};
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{Result, or_null, refused};

#[derive(Clone, Debug, PartialEq)]
pub struct BusinessInfo {
    pub name: String,
    pub address: String,
    pub email: String,
    pub phone: String,
    /// The logo, as stored: `/uploads/<file>`.
    pub logo: Option<String>,
    /// The full-page document background, as stored: `/uploads/<file>`.
    pub background: Option<String>,
    pub smtp_host: String,
    /// Stored as text, as in the original.
    pub smtp_port: String,
    pub smtp_secure: String,
    pub smtp_user: String,
    pub smtp_password: String,
    pub smtp_from: String,
    pub tax_enabled: bool,
    pub tax_rate: f64,
    pub tax_name: String,
    pub currency: String,
    pub payment_details: String,
    pub invoice_prefix: String,
    pub invoice_next_number: i64,
    pub quote_prefix: String,
    pub quote_next_number: i64,
    pub credit_prefix: String,
    pub credit_next_number: i64,
    pub payment_terms_days: i64,
    pub date_format: String,
    pub quote_valid_days: i64,
    pub default_invoice_notes: String,
    pub default_quote_notes: String,
    /// The customised email wording, as stored (JSON), or None for the built-in wording.
    pub email_templates: Option<String>,
    pub reminders_enabled: bool,
    pub reminder_interval_days: i64,
    pub reminder_max: i64,
    pub quote_pictures: bool,
    pub invoice_pictures: bool,
}

impl Default for BusinessInfo {
    /// What the original shows when there's no row (`getBusinessInfo`).
    fn default() -> Self {
        Self {
            name: "Your Business Name".into(),
            address: "123 Main St, City, State ZIP".into(),
            email: "your@email.com".into(),
            phone: "(555) 555-5555".into(),
            logo: None,
            background: None,
            smtp_host: String::new(),
            smtp_port: String::new(),
            smtp_secure: String::new(),
            smtp_user: String::new(),
            smtp_password: String::new(),
            smtp_from: String::new(),
            tax_enabled: false,
            tax_rate: 0.0,
            tax_name: "VAT".into(),
            currency: DEFAULT_CURRENCY.into(),
            payment_details: String::new(),
            invoice_prefix: "INV-".into(),
            invoice_next_number: 1,
            quote_prefix: "QUO-".into(),
            quote_next_number: 1,
            credit_prefix: "CN-".into(),
            credit_next_number: 1,
            payment_terms_days: 30,
            date_format: "YYYY/MM/DD".into(),
            quote_valid_days: 30,
            default_invoice_notes: String::new(),
            default_quote_notes: String::new(),
            email_templates: None,
            reminders_enabled: false,
            reminder_interval_days: 7,
            reminder_max: 3,
            quote_pictures: false,
            invoice_pictures: false,
        }
    }
}

fn text(r: &Row, column: &str) -> rusqlite::Result<String> {
    // Some columns are TEXT but may hold numbers (e.g. a port typed as 587)
    Ok(match r.get_ref(column)? {
        rusqlite::types::ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
        rusqlite::types::ValueRef::Integer(i) => i.to_string(),
        rusqlite::types::ValueRef::Real(f) => f.to_string(),
        _ => String::new(),
    })
}

fn from_row(r: &Row) -> rusqlite::Result<BusinessInfo> {
    let d = BusinessInfo::default();
    let int = |c: &str, fallback: i64| -> rusqlite::Result<i64> { Ok(r.get::<_, Option<f64>>(c)?.map(|v| v as i64).unwrap_or(fallback)) };
    let flag = |c: &str| -> rusqlite::Result<bool> { Ok(r.get::<_, Option<i64>>(c)?.is_some_and(|v| v != 0)) };
    let or = |s: String, fallback: &str| if s.is_empty() { fallback.to_string() } else { s };
    Ok(BusinessInfo {
        name: text(r, "name")?,
        address: text(r, "address")?,
        email: text(r, "email")?,
        phone: text(r, "phone")?,
        logo: Some(text(r, "logo")?).filter(|s| !s.is_empty()),
        background: Some(text(r, "background")?).filter(|s| !s.is_empty()),
        smtp_host: text(r, "smtp_host")?,
        smtp_port: text(r, "smtp_port")?,
        smtp_secure: text(r, "smtp_secure")?,
        smtp_user: text(r, "smtp_user")?,
        smtp_password: text(r, "smtp_password")?,
        smtp_from: text(r, "smtp_from")?,
        tax_enabled: flag("tax_enabled")?,
        tax_rate: r.get::<_, Option<f64>>("tax_rate")?.unwrap_or(0.0),
        tax_name: or(text(r, "tax_name")?, "VAT"),
        currency: or(text(r, "currency")?, DEFAULT_CURRENCY),
        payment_details: text(r, "payment_details")?,
        invoice_prefix: r.get::<_, Option<String>>("invoice_prefix")?.unwrap_or(d.invoice_prefix),
        invoice_next_number: int("invoice_next_number", 1)?,
        quote_prefix: r.get::<_, Option<String>>("quote_prefix")?.unwrap_or(d.quote_prefix),
        quote_next_number: int("quote_next_number", 1)?,
        credit_prefix: r.get::<_, Option<String>>("credit_prefix")?.unwrap_or(d.credit_prefix),
        credit_next_number: int("credit_next_number", 1)?,
        payment_terms_days: inv_core::dates::payment_terms_days(r.get::<_, Option<f64>>("payment_terms_days")?),
        date_format: inv_core::dates::clean_date_format(r.get::<_, Option<String>>("date_format")?.as_deref()).to_string(),
        quote_valid_days: int("quote_valid_days", 30)?,
        default_invoice_notes: text(r, "default_invoice_notes")?,
        default_quote_notes: text(r, "default_quote_notes")?,
        email_templates: Some(text(r, "email_templates")?).filter(|s| !s.is_empty()),
        reminders_enabled: flag("reminders_enabled")?,
        reminder_interval_days: int("reminder_interval_days", 7)?,
        reminder_max: int("reminder_max", 3)?,
        quote_pictures: flag("quote_pictures")?,
        invoice_pictures: flag("invoice_pictures")?,
    })
}

/// The business info (the defaults if the row is missing).
pub fn get(conn: &Connection) -> Result<BusinessInfo> {
    Ok(conn.query_row("SELECT * FROM business_info LIMIT 1", [], from_row).optional()?.unwrap_or_default())
}

/// The currency new documents and services use.
pub fn currency(conn: &Connection) -> Result<String> {
    let c: Option<Option<String>> = conn.query_row("SELECT currency FROM business_info LIMIT 1", [], |r| r.get(0)).optional()?;
    Ok(c.flatten().filter(|c| !c.is_empty()).unwrap_or_else(|| DEFAULT_CURRENCY.into()))
}

/// The checks the original makes before saving (`PUT /api/business`).
fn check(info: &BusinessInfo) -> Result<()> {
    if info.name.trim().is_empty() {
        return refused("The business name is required");
    }
    if !is_supported_currency(&info.currency) {
        return refused("Unsupported currency");
    }
    if !DATE_FORMATS.contains(&info.date_format.as_str()) {
        return refused("Unknown date format");
    }
    if ![info.payment_terms_days, info.quote_valid_days].iter().all(|d| (0..=365).contains(d)) {
        return refused("Payment terms and quote validity must be whole days, 0 to 365");
    }
    if [info.invoice_next_number, info.quote_next_number, info.credit_next_number].iter().any(|n| *n < 1) {
        return refused("Next numbers must be whole numbers of 1 or more");
    }
    if [&info.invoice_prefix, &info.quote_prefix, &info.credit_prefix].iter().any(|p| p.chars().count() > 20) {
        return refused("Number prefixes can be at most 20 characters");
    }
    Ok(())
}

/// Saves the business info. The logo and background are changed with `set_logo` /
/// `set_background`. Like the original, reminder settings below 1 keep their saved value.
pub fn save(conn: &Connection, info: &BusinessInfo) -> Result<()> {
    check(info)?;
    let existing = get(conn)?;
    let keep = |v: i64, old: i64| if v >= 1 { v } else { old };
    let has_row = conn.query_row("SELECT 1 FROM business_info WHERE id = 1", [], |_| Ok(())).optional()?.is_some();
    if !has_row {
        conn.execute("INSERT INTO business_info (id, name) VALUES (1, ?1)", [&info.name])?;
    }
    conn.execute(
        "UPDATE business_info SET name = ?1, address = ?2, email = ?3, phone = ?4,
            smtp_host = ?5, smtp_port = ?6, smtp_secure = ?7, smtp_user = ?8, smtp_password = ?9, smtp_from = ?10,
            tax_enabled = ?11, tax_rate = ?12, tax_name = ?13, currency = ?14, payment_details = ?15,
            invoice_prefix = ?16, invoice_next_number = ?17, quote_prefix = ?18, quote_next_number = ?19,
            credit_prefix = ?20, credit_next_number = ?21,
            reminders_enabled = ?22, reminder_interval_days = ?23, reminder_max = ?24,
            payment_terms_days = ?25, quote_valid_days = ?26, default_invoice_notes = ?27, default_quote_notes = ?28,
            email_templates = ?29, date_format = ?30, quote_pictures = ?31, invoice_pictures = ?32
         WHERE id = 1",
        params![
            info.name,
            or_null(&info.address),
            or_null(&info.email),
            or_null(&info.phone),
            or_null(&info.smtp_host),
            or_null(&info.smtp_port),
            or_null(&info.smtp_secure),
            or_null(&info.smtp_user),
            or_null(&info.smtp_password),
            or_null(&info.smtp_from),
            info.tax_enabled as i64,
            if info.tax_rate.is_finite() { info.tax_rate } else { 0.0 },
            if info.tax_name.is_empty() { "VAT" } else { info.tax_name.as_str() },
            info.currency,
            or_null(&info.payment_details),
            info.invoice_prefix,
            info.invoice_next_number,
            info.quote_prefix,
            info.quote_next_number,
            info.credit_prefix,
            info.credit_next_number,
            info.reminders_enabled as i64,
            keep(info.reminder_interval_days, existing.reminder_interval_days),
            keep(info.reminder_max, existing.reminder_max),
            info.payment_terms_days,
            info.quote_valid_days,
            or_null(info.default_invoice_notes.trim()),
            or_null(info.default_quote_notes.trim()),
            info.email_templates,
            info.date_format,
            info.quote_pictures as i64,
            info.invoice_pictures as i64,
        ],
    )?;
    Ok(())
}

/// Sets (Some) or removes (None) the logo. Returns the previous one, so its file can be deleted.
pub fn set_logo(conn: &Connection, logo: Option<&str>) -> Result<Option<String>> {
    let before = get(conn)?.logo;
    conn.execute("UPDATE business_info SET logo = ?1", [logo])?;
    Ok(before)
}

/// Sets (Some) or removes (None) the document background. Returns the previous one.
pub fn set_background(conn: &Connection, background: Option<&str>) -> Result<Option<String>> {
    let before = get(conn)?.background;
    conn.execute("UPDATE business_info SET background = ?1", [background])?;
    Ok(before)
}
