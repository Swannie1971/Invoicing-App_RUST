# DN Invoicing

A free invoicing app for small businesses: clients, products and services, quotes, invoices,
payments, credit notes, recurring invoices, reports, PDFs and email. It runs as a single Windows
`.exe` with no installer and updates itself from devnode.co.za.

It is a Rust rewrite of the original Invoicing App (Bun + Express), part of the devnode family
alongside Rust Command Deck and the 7 Days to Die Server Manager.

## Building and running

Double-click **`Build and Run.cmd`**. It builds the app (the first build takes a few minutes, later
ones take seconds) and starts `target\release\DNInvoicing.exe`. Close the app before building again.

By hand: `cargo build --release -p dn-invoicing`. Tests: `cargo test --workspace`.

## Where the data lives

Everything is kept in **`%APPDATA%\DN Invoicing\`**:

| What | Where |
|---|---|
| The database (encrypted) | `invoicing.dninv` |
| Logo, document background, product pictures | `uploads\` |
| Backups (encrypted, pictures included) | `backups\invoicing-YYYY-MM-DD_HH-MM-SS.dninv` |

The exe itself holds no data, so it can be moved or replaced freely.

The database **and the backups** are encrypted. They open only with the login's password or with
the recovery key shown when the login is created; a backup opens with the login (or recovery key)
that was in use when it was made. Keep the recovery key somewhere safe: without the password or the
recovery key the data can't be opened by anyone, including us. Inside, it's the same SQLite
database as the original Invoicing App's.

A backup is made daily (the newest 14 are kept) and on request. Restoring one first backs up the
data as it is, so a restore can be undone; the login stays the current one.

On first launch the app offers to import an existing Invoicing App folder (its
`data\invoicing.db` and `uploads\`). The old app's files are only read, never changed.

## Layout

| Crate | What it holds |
|---|---|
| `inv-core` | The rules: lines, tax, discounts, balances, numbering, deposits, credit notes, dates. No I/O, unit-tested. |
| `inv-infra` | SQLite, PDFs, email, files, backups, self-update. |
| `inv-app` | The egui desktop app (package `dn-invoicing`, exe `DNInvoicing.exe`). |

## Logo

The DN Invoicing logo and app icon are drawn by `tools/logo/make_logo.py` (Python with Pillow). It
writes the full logo for light and dark backgrounds and the square mark to `assets/brand/`, and the
app icon to `crates/inv-app/assets/` (`logo.png`, and `logo.ico` with sizes 16-256).

## Rewrite progress

| Phase | Scope | Status |
|---|---|---|
| 0 | Workspace, theme, sidebar, icon, Build and Run.cmd, an empty window | **done** |
| 1 | `inv-core`: lines, tax, discounts, balances, numbering, deposits, credit rules, dates, recurring dates, checked against the original app's JavaScript | **done** |
| 2 | PDFs: a Rust port of the original's PDFKit drawing. Invoice, quote, credit note, statement and price check, all pixel-identical to the original | **done** |
| 3 | `inv-infra`: same schema, encrypted database with login and recovery key, all records and rules, uploads, import of an old Invoicing App folder, encrypted backups with restore, PDFs from the database, email (SMTP, editable wording, reminders, recurring auto-send), reports and CSV exports | **done** |
| 4 | Screens (**done:** lock screen and first launch, Clients, Products & services, Invoices with the line editor, Payments, Credit notes, Quotes with deposits and converting, Recurring invoices, Dashboard, Reports with charts and CSV exports, Business info, Settings with login, recovery key and backups). To do: the Help page | in progress |
| 5 | Self-update, `release.ps1`, first release to devnode | |
| 6 | Launch: devnode page and free download | |
