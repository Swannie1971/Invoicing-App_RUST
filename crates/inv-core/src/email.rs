//! Email wording: the default subject and message for each kind of email, `{placeholders}`,
//! the drafts shown (editable) in the email form, and recipient checks.
//! Reference: `src/services/emailDrafts.js`, `emailFields` / `checkRecipients` / `saveBusinessInfo`
//! in `src/server.js`, and `messageToHtml` in `EmailService.js`.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Statement,
    Invoice,
    Quote,
    Reminder,
    Credit,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Statement, Kind::Invoice, Kind::Quote, Kind::Reminder, Kind::Credit];

    /// The key used in the saved wording (`email_templates` JSON).
    pub fn key(self) -> &'static str {
        match self {
            Kind::Statement => "statement",
            Kind::Invoice => "invoice",
            Kind::Quote => "quote",
            Kind::Reminder => "reminder",
            Kind::Credit => "credit",
        }
    }

    /// The placeholders this kind of email can use (shown as a hint).
    pub fn placeholders(self) -> &'static [&'static str] {
        match self {
            Kind::Invoice => &["client", "number", "amount", "due_date", "site", "business"],
            Kind::Quote => &["client", "number", "amount", "valid_until", "site", "business"],
            Kind::Reminder => &["client", "number", "amount_due", "due_date", "days_overdue", "business"],
            Kind::Credit => &["client", "number", "amount", "invoice", "reason", "business"],
            Kind::Statement => &["client", "balance", "date", "business"],
        }
    }

    /// The built-in (subject, message).
    pub fn default_template(self) -> (&'static str, &'static str) {
        match self {
            Kind::Statement => (
                "Account statement from {business}",
                "Dear {client},\n\nPlease find attached your account statement as at {date}. The balance due on your account is {balance}.\n\nIf you have any questions about it, just reply to this email.\n\nKind regards,\n{business}",
            ),
            Kind::Invoice => (
                "Invoice {number} from {business}",
                "Dear {client},\n\nPlease find attached invoice {number} for {amount}, due on {due_date}.\n\nThank you for your business!\n\nKind regards,\n{business}",
            ),
            Kind::Quote => (
                "Quotation {number} from {business}",
                "Dear {client},\n\nPlease find attached our quotation {number} for {amount}, valid until {valid_until}.\n\nIf you'd like to go ahead, or have any questions, just reply to this email.\n\nKind regards,\n{business}",
            ),
            Kind::Reminder => (
                "Reminder: invoice {number} is overdue",
                "Dear {client},\n\nThis is a friendly reminder that invoice {number} was due on {due_date} ({days_overdue} ago). The amount still outstanding is {amount_due}.\n\nThe invoice is attached again for your convenience. If you've already paid, thank you, and please ignore this reminder.\n\nKind regards,\n{business}",
            ),
            Kind::Credit => (
                "Credit note {number} from {business}",
                "Dear {client},\n\nPlease find attached credit note {number} for {amount}, against invoice {invoice}.\n\nReason: {reason}\n\nThis amount has been deducted from what you owe on that invoice.\n\nKind regards,\n{business}",
            ),
        }
    }
}

/// The customised wording, as saved: only what differs from the defaults.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Templates {
    custom: BTreeMap<String, (Option<String>, Option<String>)>,
}

impl Templates {
    /// Reads the saved `email_templates` JSON (`{"invoice": {"subject": "..."}, ...}`). Anything
    /// unreadable counts as no customisation.
    pub fn from_json(json: Option<&str>) -> Templates {
        let mut custom = BTreeMap::new();
        if let Some(serde_json::Value::Object(map)) = json.and_then(|j| serde_json::from_str(j).ok()) {
            for (kind, v) in map {
                let get = |part: &str| v.get(part).and_then(|s| s.as_str()).map(str::to_string);
                custom.insert(kind, (get("subject"), get("message")));
            }
        }
        Templates { custom }
    }

    /// The wording for one kind: the saved one, or the default for anything blank.
    pub fn get(&self, kind: Kind) -> (String, String) {
        let (dsub, dmsg) = kind.default_template();
        let (sub, msg) = self.custom.get(kind.key()).cloned().unwrap_or((None, None));
        let pick = |v: Option<String>, d: &str| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| d.to_string());
        (pick(sub, dsub), pick(msg, dmsg))
    }

    /// The wording as edited in Business Info, stored as JSON: only parts that differ from the
    /// defaults (so unchanged emails keep following them). None when nothing differs.
    pub fn to_json(edited: &[(Kind, String, String)]) -> Option<String> {
        let mut out = serde_json::Map::new();
        for (kind, subject, message) in edited {
            let (dsub, dmsg) = kind.default_template();
            let mut entry = serde_json::Map::new();
            for (part, value, default) in [("subject", subject, dsub), ("message", message, dmsg)] {
                let value = value.replace("\r\n", "\n").trim().to_string();
                if !value.is_empty() && value != default {
                    entry.insert(part.into(), value.into());
                }
            }
            if !entry.is_empty() {
                out.insert(kind.key().into(), entry.into());
            }
        }
        (!out.is_empty()).then(|| serde_json::Value::Object(out).to_string())
    }
}

/// Replaces `{placeholders}`; unknown ones are left as typed, so mistakes are visible.
pub fn fill(text: &str, values: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) if close > 0 && after[..close].chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
                let key = &after[..close];
                match values.iter().find(|(k, _)| *k == key) {
                    Some((_, v)) => out.push_str(v),
                    None => out.push_str(&rest[open..open + close + 2]),
                }
                rest = &after[close + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// An email ready to edit or send.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub to: String,
    pub cc: String,
    pub subject: String,
    pub message: String,
}

/// Fills a template: the subject on one line, and blank lines left by an empty placeholder
/// (e.g. no site) tidied up.
pub fn render(kind: Kind, templates: &Templates, to: &str, values: &[(&str, String)]) -> Draft {
    let (subject, message) = templates.get(kind);
    let subject = fill(&subject, values).split_whitespace().collect::<Vec<_>>().join(" ");
    let mut message = fill(&message, values);
    while message.contains("\n\n\n") {
        message = message.replace("\n\n\n", "\n\n");
    }
    Draft { to: to.to_string(), cc: String::new(), subject, message: message.trim().to_string() }
}

/// The client's name for the greeting ("Sir/Madam" when blank).
pub fn greeting_name(client_name: &str) -> String {
    if client_name.is_empty() { "Sir/Madam".into() } else { client_name.to_string() }
}

/// "1 day" / "3 days".
pub fn days_text(days: i64) -> String {
    if days == 1 { "1 day".into() } else { format!("{days} days") }
}

/// Days an invoice is overdue (at least 1).
pub fn days_overdue(due_date: chrono::NaiveDate, today: chrono::NaiveDate) -> i64 {
    (today - due_date).num_days().max(1)
}

/// The form's fields, falling back to the draft for anything left blank (`emailFields`).
pub fn fields(edited: &Draft, draft: &Draft) -> Draft {
    let subject = edited.subject.trim();
    let message = edited.message.trim();
    Draft {
        to: edited.to.trim().to_string(),
        cc: edited.cc.trim().to_string(),
        subject: if subject.is_empty() { draft.subject.clone() } else { subject.to_string() },
        message: if message.is_empty() { draft.message.clone() } else { message.to_string() },
    }
}

/// The addresses in a To or CC field (separated by commas or semicolons).
pub fn addresses(list: &str) -> Vec<String> {
    list.split([',', ';']).map(str::trim).filter(|a| !a.is_empty()).map(str::to_string).collect()
}

fn looks_valid(address: &str) -> bool {
    // ^[^\s@]+@[^\s@]+\.[^\s@]+$
    let Some((local, domain)) = address.split_once('@') else { return false };
    let ok = |s: &str| !s.is_empty() && !s.contains(char::is_whitespace) && !s.contains('@');
    let Some(dot) = domain.rfind('.') else { return false };
    ok(local) && ok(&domain[..dot]) && ok(&domain[dot + 1..]) && domain[..dot].chars().all(|c| !c.is_whitespace())
}

/// Checks the To and CC addresses (`checkRecipients`).
pub fn check_recipients(to: &str, cc: &str) -> Result<(), String> {
    if addresses(to).is_empty() {
        return Err("Enter the email address to send to".into());
    }
    match addresses(to).into_iter().chain(addresses(cc)).find(|a| !looks_valid(a)) {
        Some(bad) => Err(format!("\"{bad}\" doesn't look like an email address")),
        None => Ok(()),
    }
}

/// The typed message as simple HTML: paragraphs and line breaks, nothing interpreted.
pub fn message_to_html(message: &str) -> String {
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;");
    let mut paragraphs = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in message.trim().split('\n') {
        if line.trim().is_empty() {
            if !current.is_empty() {
                paragraphs.push(std::mem::take(&mut current));
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        paragraphs.push(current);
    }
    let body: String = paragraphs
        .iter()
        .map(|p| format!("<p style=\"margin: 0 0 14px;\">{}</p>", escape(&p.join("\n")).replace('\n', "<br>")))
        .collect();
    format!("<!DOCTYPE html><html><body style=\"font-family: Arial, Helvetica, sans-serif; font-size: 15px; line-height: 1.5; color: #222;\">{body}</body></html>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invoice_draft_with_defaults() {
        let d = render(
            Kind::Invoice,
            &Templates::default(),
            "j@example.com",
            &[("client", "Jordan".into()), ("business", "Sample Co".into()), ("number", "INV-0042".into()), ("amount", "$2501.65".into()), ("due_date", "10/31/2026".into()), ("site", String::new())],
        );
        assert_eq!(d.subject, "Invoice INV-0042 from Sample Co");
        assert_eq!(d.message, "Dear Jordan,\n\nPlease find attached invoice INV-0042 for $2501.65, due on 10/31/2026.\n\nThank you for your business!\n\nKind regards,\nSample Co");
    }

    #[test]
    fn placeholders_and_tidying() {
        let v = [("client", "A".to_string()), ("site", String::new())];
        assert_eq!(fill("Hi {client}, {unknown} {site}! {", &v), "Hi A, {unknown} ! {");
        let t = Templates::from_json(Some(r#"{"invoice":{"subject":"  {client}   says   hi  ","message":"Top\n\n{site}\n\nBottom"}}"#));
        let d = render(Kind::Invoice, &t, "", &v);
        assert_eq!(d.subject, "A says hi");
        assert_eq!(d.message, "Top\n\nBottom");
        // A kind with no customisation uses the default
        assert_eq!(t.get(Kind::Quote).0, "Quotation {number} from {business}");
        assert_eq!(Templates::from_json(Some("not json")), Templates::default());
    }

    #[test]
    fn only_changed_wording_is_saved() {
        let (dsub, dmsg) = Kind::Invoice.default_template();
        assert_eq!(Templates::to_json(&[(Kind::Invoice, dsub.into(), dmsg.into())]), None);
        let json = Templates::to_json(&[(Kind::Invoice, "Your invoice {number}".into(), format!("{dmsg}\r\n"))]).unwrap();
        assert_eq!(json, r#"{"invoice":{"subject":"Your invoice {number}"}}"#);
        assert_eq!(Templates::from_json(Some(&json)).get(Kind::Invoice), ("Your invoice {number}".into(), dmsg.into()));
    }

    #[test]
    fn recipients() {
        assert_eq!(check_recipients(" ", ""), Err("Enter the email address to send to".into()));
        assert_eq!(check_recipients("a@b.co; c@d.org", "e@f.net,"), Ok(()));
        assert_eq!(check_recipients("a@b.co", "bad@nodot"), Err("\"bad@nodot\" doesn't look like an email address".into()));
        assert_eq!(check_recipients("a b@c.de", ""), Err("\"a b@c.de\" doesn't look like an email address".into()));
        assert_eq!(addresses("a@b.co, ;c@d.org"), ["a@b.co", "c@d.org"]);
    }

    #[test]
    fn edited_fields_fall_back_to_the_draft() {
        let draft = Draft { to: "a@b.co".into(), cc: String::new(), subject: "S".into(), message: "M".into() };
        let edited = Draft { to: " x@y.zz ".into(), cc: String::new(), subject: "  ".into(), message: "Mine".into() };
        assert_eq!(fields(&edited, &draft), Draft { to: "x@y.zz".into(), cc: String::new(), subject: "S".into(), message: "Mine".into() });
    }

    #[test]
    fn html_message() {
        assert_eq!(
            message_to_html("Hi <b>&\nthere\n\n\nBye"),
            "<!DOCTYPE html><html><body style=\"font-family: Arial, Helvetica, sans-serif; font-size: 15px; line-height: 1.5; color: #222;\"><p style=\"margin: 0 0 14px;\">Hi &lt;b&gt;&amp;<br>there</p><p style=\"margin: 0 0 14px;\">Bye</p></body></html>"
        );
        assert_eq!(days_text(1), "1 day");
        let d = |s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        assert_eq!(days_overdue(d("2026-11-20"), d("2026-11-30")), 10);
        assert_eq!(days_overdue(d("2026-11-30"), d("2026-11-30")), 1);
    }
}
