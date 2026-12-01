//! Sending email over SMTP, with the settings from Business Info. Port of `EmailService.js`.
//!
//! One deliberate difference: the original switched off checking of the mail server's
//! certificate (`rejectUnauthorized: false`), so anyone able to sit between the PC and the mail
//! server could read the email password and the documents. DN Invoicing checks it, using the
//! Windows certificate store.

use std::time::Duration;

use inv_core::email::{Draft, addresses, message_to_html};
use lettre::message::header::ContentType;
use lettre::message::{Attachment, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{Message, SmtpTransport, Transport};

use crate::store::business::BusinessInfo;

/// A user-facing reason an email couldn't be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailError(pub String);

impl std::fmt::Display for EmailError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EmailError {}

/// The mail server settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmtpSettings {
    pub host: String,
    pub port: u16,
    /// TLS from the start (usually port 465). Otherwise STARTTLS is used when the server
    /// offers it (usually port 587), as in the original.
    pub secure: bool,
    pub user: String,
    pub password: String,
    /// The address emails come from (the user name if blank).
    pub from: String,
    /// The name emails come from: the business name.
    pub sender_name: String,
    /// Only for tests against a local mock server: no TLS at all.
    #[doc(hidden)]
    pub plain_for_tests: bool,
}

impl SmtpSettings {
    /// The settings from Business Info, or None if host, user and password aren't all filled in
    /// (`smtpConfigured`).
    pub fn from_business(info: &BusinessInfo) -> Option<SmtpSettings> {
        if info.smtp_host.trim().is_empty() || info.smtp_user.trim().is_empty() || info.smtp_password.is_empty() {
            return None;
        }
        let name = info.name.trim();
        Some(SmtpSettings {
            host: info.smtp_host.trim().to_string(),
            port: info.smtp_port.trim().parse().ok().filter(|p| *p > 0).unwrap_or(587),
            secure: info.smtp_secure.trim() == "true",
            user: info.smtp_user.trim().to_string(),
            password: info.smtp_password.clone(),
            from: Some(info.smtp_from.trim()).filter(|f| !f.is_empty()).unwrap_or(info.smtp_user.trim()).to_string(),
            sender_name: if name.is_empty() { "DN Invoicing".into() } else { name.to_string() },
            plain_for_tests: false,
        })
    }

    fn transport(&self) -> Result<SmtpTransport, EmailError> {
        let mut builder = SmtpTransport::builder_dangerous(&self.host).port(self.port);
        if !self.plain_for_tests {
            let params = TlsParameters::new(self.host.clone()).map_err(|e| EmailError(format!("Email security settings failed: {e}")))?;
            builder = builder.tls(if self.secure { Tls::Wrapper(params) } else { Tls::Opportunistic(params) });
        }
        Ok(builder
            .credentials(Credentials::new(self.user.clone(), self.password.clone()))
            .timeout(Some(Duration::from_secs(10)))
            .build())
    }

    fn from_mailbox(&self) -> Result<Mailbox, EmailError> {
        let address = self.from.parse().map_err(|_| EmailError(format!("\"{}\" (the From address in the email settings) isn't an email address", self.from)))?;
        Ok(Mailbox::new(Some(self.sender_name.clone()), address))
    }
}

/// Turns a sending failure into the original's wording where it has one.
fn explain(e: lettre::transport::smtp::Error) -> EmailError {
    let text = e.to_string();
    let lower = text.to_lowercase();
    if e.is_tls() || lower.contains("certificate") {
        EmailError(format!(
            "The mail server's security certificate couldn't be verified, so nothing was sent. Check the host name in the email settings. ({text})"
        ))
    } else if e.status().is_some_and(|c| c.to_string().starts_with("535") || c.to_string().starts_with("534")) || lower.contains("authentication") {
        EmailError("Authentication failed. Please check your username and password.".into())
    } else if e.is_timeout() || lower.contains("connection") || lower.contains("network") || lower.contains("resolve") {
        EmailError("Cannot connect to SMTP server. Please check host and port.".into())
    } else {
        EmailError(text)
    }
}

/// Sends an email (To/CC may hold several addresses) with an optional PDF attached. The message
/// goes as plain text and as simple HTML.
pub fn send(settings: &SmtpSettings, draft: &Draft, attachment: Option<(&str, &[u8])>) -> Result<(), EmailError> {
    let mut builder = Message::builder().from(settings.from_mailbox()?).subject(draft.subject.clone());
    for (field, list) in [("to", &draft.to), ("cc", &draft.cc)] {
        for a in addresses(list) {
            let mailbox: Mailbox = a.parse().map_err(|_| EmailError(format!("\"{a}\" doesn't look like an email address")))?;
            builder = if field == "to" { builder.to(mailbox) } else { builder.cc(mailbox) };
        }
    }
    let body = MultiPart::alternative()
        .singlepart(SinglePart::builder().header(ContentType::TEXT_PLAIN).body(draft.message.clone()))
        .singlepart(SinglePart::builder().header(ContentType::TEXT_HTML).body(message_to_html(&draft.message)));
    let content = match attachment {
        Some((name, bytes)) => MultiPart::mixed()
            .multipart(body)
            .singlepart(Attachment::new(name.to_string()).body(bytes.to_vec(), ContentType::parse("application/pdf").unwrap())),
        None => body,
    };
    let message = builder.multipart(content).map_err(|e| EmailError(e.to_string()))?;
    settings.transport()?.send(&message).map_err(explain)?;
    Ok(())
}

/// "Test" in the email settings: sends a test email to the From address. Returns where it went.
pub fn send_test(settings: &SmtpSettings) -> Result<String, EmailError> {
    let draft = Draft {
        to: settings.from.clone(),
        cc: String::new(),
        subject: "SMTP Test - DN Invoicing".into(),
        message: "This is a test email from DN Invoicing.\n\nYour email settings are working correctly!".into(),
    };
    send(settings, &draft, None).map_err(|e| EmailError(format!("SMTP connection failed: {e}")))?;
    Ok(settings.from.clone())
}
