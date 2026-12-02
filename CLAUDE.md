# DN Invoicing: notes for Claude

## What this is

**DN Invoicing** is a **Rust rewrite of the Invoicing App**, built as a standalone Windows desktop app in Swannie's **devnode** family (https://devnode.co.za), alongside Rust Command Deck and the 7 Days to Die Server Manager. It follows the family's look and habits: a native egui UI, one `.exe` with no installer, and self-updates from devnode with a SHA-256 check.

- **This folder:** `C:\Users\swann\Documents\PVT\Devtest\Invoicing-App_RUST`
- **Repo:** `Swannie1971/Invoicing-App_RUST`, **private**. Swannie creates it on GitHub. If this folder isn't a git repo yet, connect it with:
  ```
  git init
  git branch -M main
  git remote add origin https://github.com/Swannie1971/Invoicing-App_RUST.git
  ```
- **Status:** phases 0-4 done (rules, PDFs, encrypted storage, records, uploads, import, backups, email, reports). Phase 4 steps 1 (lock screen, jobs, single instance, `DN_SHOT` debug screenshots with `DN_SHOT_STATE=main:<page>[+form]` and sample data, `Run with test data.cmd`) and 2 (Clients, Products & services, shared PDF/email/confirm pieces in `views/common.rs`) done. Step 3a (Invoices page, shared line editor `views/lines.rs`, date picker in the business format) done. Step 3b (Payments, Credit notes, "Issue credit note" from the invoice menu, lists re-read on page switch) done. Step 4 (Quotes with deposits, converting and the final invoice; Recurring with date preview, pause/resume, generate now, check due; `DN_SHOT_STATE=main:quotes+convert` shows the convert dialog) done. Step 5 (Dashboard: the Bun app's stats cards and charts from under its Clients tab; Reports: period, summary, revenue chart and tables, outstanding with statements, CSV exports; `DN_SHOT_HEIGHT` and `DN_SHOT_SCROLL` for long pages) done. Step 6 (Business info: details, logo/background saved straight away, tax, numbering, defaults, email wording, pictures, reminders with "send now", SMTP with a test email; Settings: auto-lock, change login (checks the current password, `Database::check_password`), new recovery key, backups with restore; pages grouped in `app.rs` `Pages`) done. Help page (`inv-core/src/help.rs` topics, `views/help.rs` copied from 7D2D; `DN_HELP_SEARCH` for screenshots) done: **phase 4 complete**. Phase 5 code done: self-update (`inv-infra/src/self_update.rs`, `inv-core/src/app_update.rs`, `views/app_update.rs` dialog + Settings → Updates card; Install update makes a backup first; `DN_SHOT_STATE=main:dashboard+update` shows the dialog) and `release.ps1` (copied from 7D2D). First release 1.0.1 published. Fixes from Swannie's testing of 1.0.1: list rows centred (`common::table`, `common::stack`), lists scroll sideways when the window is too narrow (`common::list_card`), pictures loaded as bytes (`common::picture_uri`; egui's file loader failed), green messages go after `notice_seconds` (default 15; errors stay), accent colour for the whole app: menu, highlights, selections, links and buttons under the mouse (`theme::ACCENTS`, `theme::accent()` instead of the fixed `ACCENT`, Settings → Appearance; status colours stay), COD payment terms (stored as 0 days). Debug-only: `DN_SHOT_WIDTH`, `DN_SHOT_ACCENT=<colour>` (+ `DN_SHOT_HOVER=1`). Phase 4 plan: 1 lock screen, 2 clients + products, 3 invoices/payments/credit notes, 4 quotes + recurring, 5 dashboard + reports, 6 business info + settings. Reports were checked against the Bun app's `reports.js` with `tools/js-reports.mjs` + `examples/reports_dump.rs` on a copy of its test database: no differences.

It is a **free**, general invoicing app for any small business, downloadable from devnode. It is not built for any particular client.

It must work for any country: currency, with or without VAT/tax, and any of the four date formats (US users with `MM/DD/YYYY` and no VAT are a good test case).

## The app being rewritten (the reference)

- **Code:** `C:\Users\swann\Documents\PVT\Devtest\Invoice WebApp`, repo `Swannie1971/Invoicing-App` (private). It's Bun + Express + SQLite + PDFKit, with a plain-JS web frontend, compiled to `InvoicingApp.exe`. Latest release **v1.0.13**.
- **Read first:**
  - `Invoice WebApp\docs\HANDOVER-WEBSITE.md`: the complete feature list, data model, PDF layout rules, email rules and business rules. Written for a different port, but sections 2–8 describe exactly what this app must do. Ignore its "online" sections 9–10.
  - `Invoice WebApp\README.md` and `Invoice WebApp\CLAUDE.md`.
- **Where the behaviour lives:**
  - `src/lineItems.js`: lines, discounts, per-line tax, units, cost
  - `src/numbering.js`: numbering
  - `src/overdue.js`: marking invoices overdue
  - `src/utils/dates.js`: local dates and the four date formats
  - `src/reports.js`: reports
  - `src/services/*Generator.js`: PDFs
  - `src/services/emailDrafts.js`: email wording and placeholders
  - `src/database/sqlite-setup.js`: schema
  - `src/server.js`: every rule the API enforces
- **Don't confuse it with** `Swannie1971/InvoiceApp`: an older, abandoned C#/WPF version from Feb 2026. It's not the reference.
- **Running the reference:** from `Invoice WebApp`, run `bun start` (http://localhost:3000). Its test database is `Invoice WebApp\data\invoicing.db`. Ask Swannie for the login if needed.

## Family conventions (copy from the 7D2D Rust app)

The closest model is `C:\Users\swann\Documents\PVT\Devtest\SH_7D2D_Manager_RUST` (repo `Swannie1971/SH_7D2D_Server_Manager_RUST`). Rust Command Deck (`RustCommandDeck_RUST`) is laid out the same way. **Copy their pieces and adapt them; don't invent new patterns.**

- **Workspace:** root `Cargo.toml` with `resolver = "3"`, `edition = "2024"`, and one shared `[workspace.package] version`. The release profile is `lto = "thin"`, `codegen-units = 1`, `strip = true`.
- **Crates** (7D2D uses `sdm-*`):
  - `inv-core`: pure logic and rules, no I/O, unit-tested
  - `inv-infra`: SQLite, PDFs, email, files, backups, self-update
  - `inv-app`: the egui desktop app
- **UI:** `eframe`/`egui` with the family theme, sidebar, cards and widgets. Start from `sdm-app/src/theme.rs`, `widgets.rs`, `app.rs` and the `views/` layout, including `app_update.rs`, `app_settings.rs` and `help.rs`. Dark-first.
- **Exe and icon:** `inv-app/build.rs` embeds the icon and version info with `winresource`, like `sdm-app/build.rs`. The old app's icon is `Invoice WebApp\assets\app-icon.ico`.
- **Build and Run.cmd:** refuses to build while the exe is running, then runs `cargo build --release -p <app package>` and starts it. On failure it prints *"BUILD FAILED - copy the red text above and send it to Claude."*
- **.gitignore:** `/target`, `*.pdb`, `.idea/`, `.vscode/`, `*.db`, `*.db-journal`, `/dist/`, `/release.local.psd1`
- **README:** a "Rewrite progress" table, like 7D2D's.

## How releases and updates work (the family way)

`release.ps1` (copied from 7D2D's and adapted) runs these steps, asking before each:

0. **Bump the version.** It rewrites the first `version = "..."` in the root `Cargo.toml`, runs `cargo update --workspace --offline`, and optionally commits **only** the version files.
1. **Build:** `cargo build --release -p <package>`, then copy the exe to `dist\<ExeName>-<ver>.exe`. It refuses while the app is running.
2. **Publish to the update site over SSH:**
   - Write `dist\latest.json` (no BOM): `{ version, url, size, sha256, notes, published }`.
   - `mkdir -p` the remote folder, then `scp` **the exe first and `latest.json` last**, so the site never points at a missing file.
   - Prune to the newest 5 exes.
   - Read `latest.json` back from the public URL to confirm it's live.
3. **Archive** the exe as a GitHub release (`gh release create vX.Y.Z --notes-file ...`) on the private repo.
4. **Source sync:** commit and push `main`.

How it all connects:
- **SSH details** are asked once and kept in `release.local.psd1` (git-ignored, nothing secret): `PublicUrl`, `SshTarget`, `SshPort`, `RemoteDir`, `SshKey`. Copy 7D2D's file and change `PublicUrl` and `RemoteDir`. The key is the shared one, `%USERPROFILE%\.ssh\rcd_release` (cPanel SSH).
- **The app side** is `inv-infra/src/self_update.rs` plus `inv-core/src/app_update.rs` (from 7D2D's `sdm-*` ones; downloads with blocking `ureq` + rustls/ring + the Windows certificate store, since this app has no async runtime and aws-lc doesn't build here). A test checks `MANIFEST_URL` against `release.ps1`; `cargo test -p inv-infra live_update_check -- --ignored --nocapture` asks the real site. It reads `MANIFEST_URL` (**must equal `$publicUrl` + `latest.json` in release.ps1**), downloads to `<exe>.new`, checks the size and SHA-256, then runs a small batch script that waits for the app to exit, swaps the exe (rolling back on failure) and restarts it. Debug builds never self-update.
- **Update folder (confirmed, created by Swannie):** `https://devnode.co.za/dn-invoicing/app/` (remote `public_html/dn-invoicing/app`). `release.local.psd1` is set up for it.
- `release.ps1` **must stay ASCII-only.** Windows PowerShell 5.1 reads BOM-less files as ANSI. Native tools' output is shown through `Invoke-Tool`, so their normal stderr messages don't kill the script.
- **Swannie runs releases.** Never run `release.ps1` steps 2–4, `git push` or `gh release` without asking.

## Data: keep the existing database working

- The reference app stores everything in **one SQLite file, `invoicing.db`**, plus an **`uploads\`** folder (logo, document background, product pictures, referenced in the db as `/uploads/<file>`).
  - Installed exe: `<exe folder>\data\invoicing.db` and `<exe folder>\uploads\`
  - Running from source: `data\` and `public\uploads\`
- **Use the same schema** (`rusqlite`, bundled), so an existing `invoicing.db` opens as is. Port the additive migration step from `sqlite-setup.js`: create the tables if missing, add missing columns, never drop anything.
- **Moving users across:** on first launch, offer to open or import an existing Invoicing App folder (its `data\invoicing.db` and `uploads\`), like 7D2D's first-launch import from the C# app. Never modify the old app's files.
- **Where this app keeps its data:** `%APPDATA%\DN Invoicing\` (the family convention): `invoicing.dninv` (encrypted, see decision 4 under "Deliberate differences") and `uploads\`.
- **Storage formats:** money is REAL (round to cents in code), IDs are TEXT, dates are `YYYY-MM-DD` TEXT.

## Behaviour that must match the reference exactly

The full detail is in `HANDOVER-WEBSITE.md` sections 4–8. In short:

- **Lines:** quantity × rate, with units. Discount lines are % or fixed, stored as negative amounts. Per-line tax ticks; with tax on, tax is `tax_rate`% of the ticked lines. Each line copies the service's `cost` (internal, used for profit). The server recalculates every line (`normaliseItems`).
- **Numbering:** INV-/QUO-/CN- with a prefix and next number. Used numbers are skipped, never reused.
- **Balances:** balance = total − payments − credits. An invoice becomes Paid automatically once covered, and reopens if a payment or credit is deleted. Sent invoices past their due date become Overdue.
- **Quotes:** deposit invoices (% or amount), with tax split in proportion. The final invoice carries a "Less deposit" line, so deposit + final equal the quote to the cent. A quote can't be edited once a deposit exists.
- **Credit notes:** "Full invoice" or "Part". Never more than is left to credit. They block editing or deleting their invoice, and deleting an emailed credit note shows a warning.
- **Deletion rules:** an invoice with payments can't be deleted; a client with history is archived, not deleted.
- **Dates:** **local time, never UTC.** Users may be anywhere, e.g. the US. Formats: `YYYY/MM/DD`, `MM/DD/YYYY`, `DD/MM/YYYY`, `MMM D, YYYY`.
- **PDFs** (US Letter): invoice, quote, credit note, statement (with a running balance) and the supplier price check (no selling prices).
  - The full-page **background** image goes on every page. With a background, the page border is left off and the grey boxes are drawn see-through.
  - Logo, job/site, units, discount lines, "(no VAT)" marks, optional product pictures, PAID/OVERDUE/CREDITED stamps, and a payment details box.
  - **Compare against the reference's PDFs side by side.**
- **Email** (SMTP): invoice, quote, reminder, credit note and statement. Each is drafted from editable templates with `{placeholders}`, shown in an editable form, and sent with a fresh PDF. Emailing a draft invoice marks it Sent.
- **Jobs:**
  - overdue marking and optional auto-reminders: at start, then hourly
  - recurring invoices: daily
  - backups: daily, keep 14
- **Other features:** reports (revenue, profit, outstanding with ageing), CSV exports, product export, and backups with restore.

## Plan (riskiest first)

| Phase | Scope |
|---|---|
| 0 | Workspace skeleton copied from 7D2D (crates, theme, Build and Run.cmd, .gitignore, README, icon), building and showing an empty window |
| 1 | `inv-core`: lines, tax, discounts, balances, numbering, deposits, credit rules, dates, with unit tests checked against the JS behaviour |
| 2 | **PDFs:** done as a port of PDFKit's drawing on `pdf-writer` (`inv-infra/src/pdf/`). Check any layout change with `bun tools/js-pdf.mjs <dir>`, `cargo run -p inv-infra --example pdf_sample -- <dir>`, `python tools/compare-pdfs.py <dir> 0` (must stay at 0 pixels different) |
| 3 | `inv-infra`: SQLite with the same schema and migrations, opening an existing `invoicing.db`, uploads, backups, SMTP (`lettre`) |
| 4 | `inv-app` screens: clients, products, quotes, invoices, payments, credit notes, recurring, reports, business info, settings |
| 5 | Self-update and `release.ps1`, first release to devnode |
| 6 | Launch: devnode page and free download |

## Decisions made

1. **Name:** **DN Invoicing**. Exe `DNInvoicing.exe`, data folder `%APPDATA%\DN Invoicing\`. The repo keeps its name, `Invoicing-App_RUST`.
2. **Free.** No licence keys and no Discord ordering, so skip RCD's licensing pieces.
3. **Desktop only.** No web API or web panel, so there is no `inv-api` crate.
4. **Moving users across:** no special migration for anyone. The general "import an existing Invoicing App folder" feature stays, for anyone coming from the Bun app.

## Deliberate differences from the reference

Everything else copies the Bun app exactly. These were changed on purpose (agreed with Swannie):

1. **No default logo on documents.** The Bun app prints the DevTest logo when a business hasn't uploaded one; DN Invoicing prints none, and the business name moves to the left edge.
2. **App icon and branding:** DN Invoicing's own logo (`tools/logo/make_logo.py`, `assets/brand/`).
4. **Login and an encrypted database** (the app holds sensitive details). The database is not a plain `invoicing.db` any more: it's `invoicing.dninv`, the same SQLite schema encrypted with XChaCha20-Poly1305 (`inv-infra/src/db/vault.rs`). The data key is wrapped by the login password and by a recovery key (Argon2id), both in the file's header. While unlocked, the database lives in memory; `Database::save` writes it back atomically after every change. No default `admin`/`admin123`: the first launch creates the login and shows the recovery key once. The Bun app's `users` table is kept but not used. Importing an old `invoicing.db` reads it read-only and makes an encrypted copy. Auto-lock after 15 minutes idle by default (changeable in Settings). SQLCipher was tried first but needs OpenSSL, which won't build here without a Windows Perl.
3. **No overlapping text in document headers.** The Bun app places the business name, address, email and phone (and the statement's client address) at fixed heights, so text that wraps overlaps the next line. DN Invoicing flows them: single-line details land exactly where the Bun app puts them; longer ones push the rest of the page down. (`pdf/common.rs` `add_header`, statement `add_client_info`, price check header.) The side-by-side PDF samples therefore use single-line details.
5. **Recurring "Auto-send" really emails the invoice.** The Bun app marked auto-send invoices Sent without ever emailing them (a TODO), so clients got reminders for invoices they never received. DN Invoicing makes them as drafts (`store/recurring.rs`); the daily job emails each one with its PDF and then marks it emailed (Sent). If sending fails or email isn't set up, it stays a draft and the user is told.
6. **Email checks the mail server's certificate.** The Bun app switched it off (`rejectUnauthorized: false`), which let anyone between the PC and the mail server read the email password and documents. DN Invoicing uses rustls with the Windows certificate store (`inv-infra/src/email.rs`); "TLS from the start" never falls back to an unencrypted connection. Only PNG/JPG uploads are accepted (the Bun app took any image as a logo, which then didn't print).
7. **More currencies.** The Bun app offered only ZAR and USD. DN Invoicing has 30 (`inv-core/src/money.rs` `CURRENCIES`: code, symbol, name), e.g. EUR, GBP, AUD, CAD, CHF, INR. Symbols must be printable by the PDFs' built-in fonts (WinAnsi): so the rupee is "Rs", the naira "NGN ". Amounts keep the Bun format (symbol first, a dot for cents). `PDF_SAMPLE_CURRENCY=GBP` makes the sample PDFs in another currency.

## How Swannie likes to work

- **One change at a time:** implement, test, report plainly, then wait for the go-ahead before the next.
- **Never touch real data.** Test against copies or fresh temp folders. Never send real email in tests; use a local mock SMTP server.
- **Never commit:** data, `*.db`, `dist/`, `release.local.psd1`, or client files.
- Explain things simply. Swannie isn't an accountant, and appreciates clear "what changed / how to use it" summaries.
