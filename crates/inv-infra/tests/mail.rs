//! Emailing documents and the automatic jobs, against a mock mail server that runs inside the
//! test on 127.0.0.1 (no real email is ever sent). The mock records what it receives.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use chrono::{NaiveDate, TimeZone, Utc};
use inv_core::email::Draft;
use inv_core::invoices::InvoiceStatus;
use inv_core::lines::Line;
use inv_core::recurring::Frequency;
use inv_infra::db::{Database, Kdf};
use inv_infra::mail;
use inv_infra::paths::DataDir;
use inv_infra::store::clients::{self, ClientInput};
use inv_infra::store::credit_notes::{self, CreditInput};
use inv_infra::store::invoices::{self, InvoiceInput};
use inv_infra::store::quotes::{self, QuoteInput};
use inv_infra::store::recurring::{self, RecurringInput};
use inv_infra::store::{StoreError, business};

#[derive(Clone, Debug, Default)]
struct Received {
    recipients: Vec<String>,
    data: String,
}

/// A minimal SMTP server: accepts any mail from a login with password `secret`.
struct MockSmtp {
    port: u16,
    received: Arc<Mutex<Vec<Received>>>,
}

impl MockSmtp {
    fn start() -> MockSmtp {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let received = Arc::new(Mutex::new(Vec::new()));
        let store = received.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let store = store.clone();
                std::thread::spawn(move || {
                    let mut out = stream.try_clone().unwrap();
                    let mut lines = BufReader::new(stream);
                    let mut say = |s: &str| {
                        let _ = out.write_all(s.as_bytes());
                    };
                    say("220 mock ESMTP\r\n");
                    let mut current = Received::default();
                    let mut line = String::new();
                    loop {
                        line.clear();
                        if lines.read_line(&mut line).unwrap_or(0) == 0 {
                            break;
                        }
                        let cmd = line.trim_end().to_string();
                        let upper = cmd.to_uppercase();
                        if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                            say("250-mock\r\n250-AUTH PLAIN LOGIN\r\n250 OK\r\n");
                        } else if upper.starts_with("AUTH PLAIN") {
                            let encoded = cmd.split_whitespace().nth(2).unwrap_or("");
                            let ok = decode(encoded).ends_with("\0secret");
                            say(if ok { "235 ok\r\n" } else { "535 5.7.8 Authentication credentials invalid\r\n" });
                        } else if upper.starts_with("MAIL FROM") {
                            current = Received::default();
                            say("250 ok\r\n");
                        } else if upper.starts_with("RCPT TO") {
                            current.recipients.push(cmd[8..].trim().trim_matches(['<', '>']).to_string());
                            say("250 ok\r\n");
                        } else if upper == "DATA" {
                            say("354 go\r\n");
                            let mut data = String::new();
                            loop {
                                line.clear();
                                if lines.read_line(&mut line).unwrap_or(0) == 0 || line == ".\r\n" {
                                    break;
                                }
                                data.push_str(&line);
                            }
                            current.data = data;
                            store.lock().unwrap().push(current.clone());
                            say("250 queued\r\n");
                        } else if upper == "QUIT" {
                            say("221 bye\r\n");
                            break;
                        } else {
                            say("250 ok\r\n");
                        }
                    }
                });
            }
        });
        MockSmtp { port, received }
    }

    fn all(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }
}

/// Base64 decoding for the AUTH line.
fn decode(s: &str) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bits = 0u32;
    let mut n = 0;
    let mut out = Vec::new();
    for c in s.bytes().filter(|c| *c != b'=') {
        let Some(v) = A.iter().position(|a| *a == c) else { continue };
        bits = (bits << 6) | v as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

const TODAY: &str = "2026-11-30";
fn today() -> NaiveDate {
    NaiveDate::parse_from_str(TODAY, "%Y-%m-%d").unwrap()
}

struct Setup {
    _tmp: tempfile::TempDir,
    dir: DataDir,
    db: Database,
    client: String,
    smtp: MockSmtp,
}

fn setup(password: &str) -> Setup {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::new(tmp.path().join("data"));
    let (mut db, _) = Database::create_with_kdf(&dir.database(), "Owner", "pw", Kdf::FAST_FOR_TESTS).unwrap();
    let smtp = MockSmtp::start();
    let mut info = business::get(db.conn()).unwrap();
    info.name = "Sample Co".into();
    info.currency = "USD".into();
    info.date_format = "MM/DD/YYYY".into();
    info.smtp_host = "127.0.0.1".into();
    info.smtp_port = smtp.port.to_string();
    info.smtp_user = "office@example.com".into();
    info.smtp_password = password.into();
    db.write(|tx| business::save(tx, &info)).unwrap();
    let client = db
        .write(|tx| clients::create(tx, &ClientInput { name: "Jordan".into(), email: "jordan@example.org".into(), ..Default::default() }))
        .unwrap()
        .id;
    Setup { _tmp: tmp, dir, db, client, smtp }
}

fn invoice(s: &mut Setup, due: &str) -> String {
    let input = InvoiceInput { client_id: s.client.clone(), due_date: due.into(), items: vec![Line::item("Camera", 2.0, 100.0)], ..Default::default() };
    s.db.write(|tx| invoices::create(tx, &input, today())).unwrap().id
}

fn refused<T: std::fmt::Debug>(r: Result<T, StoreError>) -> String {
    match r {
        Err(StoreError::Refused(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// The email's text part, decoded from quoted-printable just enough to read it.
fn has(r: &Received, text: &str) -> bool {
    let unfolded = r.data.replace("=\r\n", "").replace("=0A", "\n").replace("=3D", "=");
    unfolded.contains(text)
}

#[test]
fn emailing_an_invoice() {
    let mut s = setup("secret");
    let id = invoice(&mut s, "2026-12-30");
    let draft = mail::invoice_draft(s.db.conn(), &id).unwrap();
    assert_eq!(draft.to, "jordan@example.org");
    assert_eq!(draft.subject, "Invoice INV-0001 from Sample Co");
    assert!(draft.message.contains("for $200.00, due on 12/30/2026"));

    let message = mail::send_invoice(&mut s.db, &s.dir, &id, None).unwrap();
    assert_eq!(message, "Invoice sent to jordan@example.org and marked as Sent");
    let inv = invoices::get(s.db.conn(), &id).unwrap().unwrap();
    assert_eq!(inv.status, InvoiceStatus::Sent);
    assert!(inv.emailed_at.is_some());

    let got = s.smtp.all();
    assert_eq!(got.len(), 1);
    let r = &got[0];
    assert_eq!(r.recipients, ["jordan@example.org"]);
    assert!(has(r, "Subject: Invoice INV-0001 from Sample Co"));
    assert!(has(r, "From: \"Sample Co\" <office@example.com>") || has(r, "From: Sample Co <office@example.com>"));
    assert!(has(r, "filename=\"invoice_INV-0001.pdf\""));
    assert!(r.data.contains("JVBERi0"), "the PDF is attached");
    assert!(has(r, "text/html"));
    assert_eq!(mail::send_invoice(&mut s.db, &s.dir, &id, None).unwrap(), "Invoice sent to jordan@example.org");
}

#[test]
fn edited_fields_and_checks() {
    let mut s = setup("secret");
    let id = invoice(&mut s, "2026-12-30");
    let edited = Draft { to: "a@example.com; b@example.com".into(), cc: "boss@example.com".into(), subject: "Your invoice".into(), message: "Hello\n\nThanks".into() };
    mail::send_invoice(&mut s.db, &s.dir, &id, Some(&edited)).unwrap();
    let r = &s.smtp.all()[0];
    assert_eq!(r.recipients, ["a@example.com", "b@example.com", "boss@example.com"]);
    assert!(has(r, "Subject: Your invoice"));

    let bad = Draft { to: "not-an-address".into(), ..Default::default() };
    assert_eq!(refused(mail::send_invoice(&mut s.db, &s.dir, &id, Some(&bad))), "\"not-an-address\" doesn't look like an email address");
    assert_eq!(s.smtp.all().len(), 1, "nothing sent when refused");

    // Not set up: nothing sent
    let mut info = business::get(s.db.conn()).unwrap();
    info.smtp_password.clear();
    s.db.write(|tx| business::save(tx, &info)).unwrap();
    assert_eq!(refused(mail::send_invoice(&mut s.db, &s.dir, &id, None)), "Fill in the email settings under Business Info first");
}

#[test]
fn a_wrong_password_is_explained() {
    let mut s = setup("wrong");
    let id = invoice(&mut s, "2026-12-30");
    assert_eq!(refused(mail::send_invoice(&mut s.db, &s.dir, &id, None)), "Authentication failed. Please check your username and password.");
    // Not marked as sent
    assert_eq!(invoices::get(s.db.conn(), &id).unwrap().unwrap().status, InvoiceStatus::Draft);
}

#[test]
fn no_fallback_to_an_unencrypted_connection() {
    // "TLS from the start" against a server that doesn't speak TLS: refused, nothing sent
    let mut s = setup("secret");
    let mut info = business::get(s.db.conn()).unwrap();
    info.smtp_secure = "true".into();
    s.db.write(|tx| business::save(tx, &info)).unwrap();
    let id = invoice(&mut s, "2026-12-30");
    assert!(mail::send_invoice(&mut s.db, &s.dir, &id, None).is_err());
    assert!(s.smtp.all().is_empty());
}

#[test]
fn quotes_credit_notes_and_statements() {
    let mut s = setup("secret");
    let q = s.db.write(|tx| quotes::create(tx, &QuoteInput { client_id: s.client.clone(), valid_until: "2026-12-30".into(), items: vec![Line::item("Install", 1.0, 500.0)], ..Default::default() }, today())).unwrap();
    assert_eq!(mail::send_quote(&mut s.db, &s.dir, &q.id, None).unwrap(), "Quote sent to jordan@example.org");
    assert_eq!(quotes::get(s.db.conn(), &q.id).unwrap().unwrap().status, inv_core::quotes::QuoteStatus::Sent);

    let id = invoice(&mut s, "2026-12-30");
    assert_eq!(refused(mail::send_statement(&mut s.db, &s.dir, &s.client, None, today())), "This client has no sent invoices yet");
    mail::send_invoice(&mut s.db, &s.dir, &id, None).unwrap();
    let note = s.db.write(|tx| credit_notes::create(tx, &CreditInput { invoice_id: id.clone(), reason: "Returned".into(), items: vec![Line::item("Camera", 1.0, 100.0)], ..Default::default() }, today())).unwrap();
    assert_eq!(mail::send_credit_note(&mut s.db, &s.dir, &note.id, None).unwrap(), "Credit note sent to jordan@example.org");
    assert!(credit_notes::get(s.db.conn(), &note.id).unwrap().unwrap().emailed_at.is_some());

    let draft = mail::statement_draft(s.db.conn(), &s.client, today()).unwrap();
    assert!(draft.message.contains("as at 11/30/2026. The balance due on your account is $100.00."));
    assert_eq!(mail::send_statement(&mut s.db, &s.dir, &s.client, None, today()).unwrap(), "Statement sent to jordan@example.org");
    let all = s.smtp.all();
    assert!(has(all.last().unwrap(), "Statement - Jordan - 2026-11-30.pdf"));
    assert_eq!(all.len(), 4);
}

#[test]
fn reminders() {
    let mut s = setup("secret");
    let late = invoice(&mut s, "2026-11-20");
    let current = invoice(&mut s, "2026-12-30");
    for id in [&late, &current] {
        s.db.write(|tx| invoices::set_status(tx, id, InvoiceStatus::Sent)).unwrap();
    }
    assert_eq!(refused(mail::send_reminder(&mut s.db, &s.dir, &current, None, today())), "Reminders are only for overdue invoices");
    let d = mail::reminder_draft(s.db.conn(), &late, today()).unwrap();
    assert_eq!(d.subject, "Reminder: invoice INV-0001 is overdue");
    assert!(d.message.contains("was due on 11/20/2026 (10 days ago). The amount still outstanding is $200.00."));

    // The hourly job does nothing until automatic reminders are switched on
    let now = Utc.with_ymd_and_hms(2026, 11, 30, 9, 0, 0).unwrap();
    let run = mail::run_reminders(&mut s.db, &s.dir, true, now, today()).unwrap();
    assert_eq!(run.skipped.as_deref(), Some("Automatic reminders are switched off"));
    let mut info = business::get(s.db.conn()).unwrap();
    info.reminders_enabled = true;
    info.reminder_interval_days = 7;
    info.reminder_max = 2;
    s.db.write(|tx| business::save(tx, &info)).unwrap();

    let run = mail::run_reminders(&mut s.db, &s.dir, true, now, today()).unwrap();
    assert_eq!((run.sent, run.failed.len()), (1, 0));
    // Not again until 7 days later, and at most 2
    assert_eq!(mail::run_reminders(&mut s.db, &s.dir, true, now, today()).unwrap().sent, 0);
    let later = |days| Utc::now() + chrono::Duration::days(days);
    assert_eq!(mail::run_reminders(&mut s.db, &s.dir, true, later(8), today()).unwrap().sent, 1);
    assert_eq!(mail::run_reminders(&mut s.db, &s.dir, true, later(30), today()).unwrap().sent, 0);
    assert_eq!(invoices::get(s.db.conn(), &late).unwrap().unwrap().reminder_count, 2);

    // Paid in full: no reminder
    s.db.write(|tx| invoices::set_status(tx, &late, InvoiceStatus::Paid)).unwrap();
    assert!(mail::reminder_draft(s.db.conn(), &late, today()).is_err());
}

#[test]
fn recurring_auto_send_really_emails() {
    let mut s = setup("secret");
    let input = RecurringInput {
        client_id: s.client.clone(),
        frequency: Frequency::Monthly,
        interval_count: 1,
        start_date: TODAY.into(),
        end_date: String::new(),
        due_days: 14,
        auto_send: true,
        items: vec![Line::item("Monitoring", 1.0, 49.0)],
        tax: 0.0,
        notes: String::new(),
        site: String::new(),
    };
    s.db.write(|tx| recurring::create(tx, &input)).unwrap();
    let made = s.db.write(|tx| recurring::run_due(tx, today())).unwrap();
    let results = mail::send_auto_recurring(&mut s.db, &s.dir, &made);
    assert_eq!(results.len(), 1);
    assert!(results[0].1.is_ok(), "{results:?}");
    assert_eq!(invoices::get(s.db.conn(), &made[0].invoice_id).unwrap().unwrap().status, InvoiceStatus::Sent);
    assert_eq!(s.smtp.all().len(), 1);

    // Without email settings it stays a draft, and says why
    let mut info = business::get(s.db.conn()).unwrap();
    info.smtp_host.clear();
    s.db.write(|tx| business::save(tx, &info)).unwrap();
    let made = s.db.write(|tx| recurring::generate_now(tx, &made[0].recurring_id, today())).map(|g| vec![inv_infra::store::recurring::GeneratedInvoice { auto_send: true, ..g }]).unwrap();
    let results = mail::send_auto_recurring(&mut s.db, &s.dir, &made);
    assert_eq!(results[0].1, Err("Email settings are not filled in, so it was left as a draft".into()));
    assert_eq!(invoices::get(s.db.conn(), &made[0].invoice_id).unwrap().unwrap().status, InvoiceStatus::Draft);
}

#[test]
fn test_email() {
    let s = setup("secret");
    let settings = mail::settings(s.db.conn()).unwrap().unwrap();
    assert_eq!(inv_infra::email::send_test(&settings).unwrap(), "office@example.com");
    assert_eq!(s.smtp.all()[0].recipients, ["office@example.com"]);
}
