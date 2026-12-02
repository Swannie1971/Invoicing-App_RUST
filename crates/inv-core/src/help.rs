//! In-app Help: invoicing topics in four groups (same structure as the 7 Days to Die Server
//! Manager's and Rust Command Deck's Help).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    GettingStarted,
    Everyday,
    Money,
    Data,
}

impl Category {
    pub const ALL: [Category; 4] = [Category::GettingStarted, Category::Everyday, Category::Money, Category::Data];

    pub fn title(self) -> &'static str {
        match self {
            Category::GettingStarted => "GETTING STARTED",
            Category::Everyday => "EVERYDAY WORK",
            Category::Money => "TAX, PROFIT & REPORTS",
            Category::Data => "EMAIL, DATA & SAFETY",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    Text(&'static str),
    Step(&'static str),
    Code(&'static str),
    Warning(&'static str),
    Row(&'static str, &'static str),
}

impl Block {
    fn text(&self) -> String {
        match self {
            Block::Text(t) | Block::Step(t) | Block::Code(t) | Block::Warning(t) => t.to_string(),
            Block::Row(a, b) => format!("{a} {b}"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Topic {
    pub title: &'static str,
    pub summary: &'static str,
    pub category: Category,
    pub blocks: &'static [Block],
}

impl Topic {
    /// Case-insensitive search over the title, summary and every block.
    pub fn matches(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        let hay = format!("{} {} {}", self.title, self.summary, self.blocks.iter().map(Block::text).collect::<Vec<_>>().join(" ")).to_lowercase();
        q.split_whitespace().all(|w| hay.contains(w))
    }
}

use Block::*;

pub const TOPICS: &[Topic] = &[
    // ---------------- Getting started ----------------
    Topic {
        title: "First steps",
        summary: "Fill in your business details, then add clients and products.",
        category: Category::GettingStarted,
        blocks: &[
            Step("Open Business info. Fill in your business name, contact details and address: they're printed at the top of every document."),
            Step("Choose your currency and date format (for example MM/DD/YYYY in the US). If you charge VAT, GST or sales tax, switch on tax and set the rate."),
            Step("Add your logo, and your bank details under Payment details, so clients know how to pay you. Click Save."),
            Step("To email documents from the app, fill in the Email (SMTP) settings and click Send a test email (see \"Email settings\")."),
            Step("Add your clients (Clients page) and the products or services you sell (Products & services). Then you're ready to make quotes and invoices."),
        ],
    },
    Topic {
        title: "Moving from the Invoicing App",
        summary: "Bring your clients, invoices and pictures across from the older app.",
        category: Category::GettingStarted,
        blocks: &[
            Text("The first time DN Invoicing starts, it offers to import from the Invoicing App (the older web-style version)."),
            Step("Click Import from the Invoicing App... and choose the Invoicing App's folder: the one with the data folder in it."),
            Step("Choose the username and password that will open DN Invoicing, and save the recovery key it shows you."),
            Text("Everything comes across: clients, products, quotes, invoices, payments, credit notes, recurring invoices, your settings and pictures. The Invoicing App's own files are only read, never changed."),
            Warning("The old app's default login (admin) isn't used. DN Invoicing has its own login, made during the import."),
        ],
    },
    Topic {
        title: "Your login and recovery key",
        summary: "Why there's a password, what the recovery key is for, and auto-lock.",
        category: Category::GettingStarted,
        blocks: &[
            Text("Your invoicing data holds clients' details and your finances, so DN Invoicing keeps it encrypted on this PC. Only your login (or your recovery key) can open it."),
            Text("The recovery key is shown once, when the login is made. Print it or write it down and keep it somewhere safe, away from this PC."),
            Step("Forgot your password? On the login screen, click Forgot your password?, type the recovery key, and choose a new password."),
            Step("To change your username or password, go to Settings → Login. Your current password is needed."),
            Step("Lost the recovery key? Settings → Recovery key → Make a new recovery key. The old one stops working."),
            Text("The app locks itself after 15 minutes without use (change it in Settings → Security). Click Lock at the bottom of the sidebar to lock it straight away."),
            Warning("Without your password and your recovery key, nobody can open your data, not even us."),
        ],
    },
    // ---------------- Everyday work ----------------
    Topic {
        title: "Make and send an invoice",
        summary: "Create an invoice, check the PDF, and email it to the client.",
        category: Category::Everyday,
        blocks: &[
            Step("Invoices → Create invoice. Choose the client; the number, date and due date are filled in for you."),
            Step("Add lines: pick a product to fill in its description, unit and price, or type your own. + Add discount adds a discount (a % or an amount)."),
            Step("Click Create invoice. It starts as a Draft."),
            Step("Click PDF to check it, then Email to send it with the PDF attached. You can change the wording before sending."),
            Text("Emailing a draft marks it Sent. If you send it another way (printed, WhatsApp...), use ⋯ → Change status → Sent."),
            Text("A sent invoice past its due date turns Overdue by itself. Once payments (and credit notes) cover it, it turns Paid."),
        ],
    },
    Topic {
        title: "Record a payment",
        summary: "Mark money received against an invoice.",
        category: Category::Everyday,
        blocks: &[
            Step("Payments → Record payment. Choose the invoice, then the amount, date and how it was paid."),
            Text("The invoice's balance goes down. When nothing is left to pay, it turns Paid automatically."),
            Text("Deleting a payment reopens the invoice. An invoice with payments can't be deleted: delete its payments first, or issue a credit note."),
        ],
    },
    Topic {
        title: "Quotes, deposits and the final invoice",
        summary: "Quote first, take a deposit, then invoice the rest.",
        category: Category::Everyday,
        blocks: &[
            Step("Quotes → Create quote. It works like an invoice, with a valid-until date instead of a due date."),
            Step("Email it, and change its status (⋯ → Change status) when the client accepts or declines."),
            Step("Click Convert. Choose Full invoice for everything at once, or Deposit invoice for part of it now (a % or an amount)."),
            Step("After a deposit, the button says Final invoice. It makes the closing invoice with a \"Less deposit\" line, so the deposit and the final invoice add up to the quote exactly."),
            Warning("Once a deposit has been invoiced, the quote can't be edited any more: the deposit was based on it."),
        ],
    },
    Topic {
        title: "Credit notes",
        summary: "Reduce or cancel what a client owes on an invoice.",
        category: Category::Everyday,
        blocks: &[
            Text("A credit note is how you take money off an invoice after it was sent: a refund, returned goods, or a mistake."),
            Step("On the invoice, choose ⋯ → Issue credit note (or Credit notes → Issue credit note)."),
            Step("Choose Full invoice to cancel everything that's left, or Part of the invoice to credit some lines or amounts. Add a reason."),
            Text("You can never credit more than is left on the invoice. An invoice with credit notes can't be edited or deleted."),
            Warning("If you delete a credit note you've already emailed, the client still has the copy you sent. You're warned first."),
        ],
    },
    Topic {
        title: "Recurring invoices",
        summary: "Invoice the same thing every week, month or year, automatically.",
        category: Category::Everyday,
        blocks: &[
            Step("Recurring → Create recurring invoice. Choose the client, how often (e.g. every 1 month), the start date and the lines."),
            Step("Tick Email each invoice to the client automatically if you want them sent without you."),
            Text("Each day the app makes the invoices that are due. Check due now does it straight away; Generate now makes the next one early."),
            Text("Emailed invoices are marked Sent. If one can't be emailed (for example, email isn't set up), it stays a Draft and you're told."),
            Text("Pause stops a schedule without deleting it; Resume starts it again. ⋯ → Invoices made lists what it has made."),
            Warning("The app has to be running for invoices to be made. If it was closed on the day, the invoice is made the next time the app is open."),
        ],
    },
    Topic {
        title: "Overdue invoices and reminders",
        summary: "Remind clients who are late paying.",
        category: Category::Everyday,
        blocks: &[
            Text("A sent invoice past its due date is marked Overdue automatically."),
            Step("To remind a client yourself: on the overdue invoice, choose ⋯ → Send payment reminder. It emails a polite reminder with the invoice attached."),
            Step("To let the app do it: Business info → Overdue reminders → Send reminders automatically. Choose how often and how many reminders per invoice."),
            Text("Send all due reminders now (same place) sends every reminder that's due straight away."),
        ],
    },
    Topic {
        title: "Statements",
        summary: "Show a client everything they've been invoiced and paid.",
        category: Category::Everyday,
        blocks: &[
            Text("A statement lists a client's invoices, payments and credit notes with a running balance, and what they owe now."),
            Step("Clients → Statement opens it as a PDF; Email sends it to the client."),
            Text("Reports → Outstanding per client has the same Statement and Email buttons for everyone who owes you money."),
        ],
    },
    // ---------------- Tax, profit & reports ----------------
    Topic {
        title: "Tax (VAT, GST, sales tax)",
        summary: "Charge tax on some or all lines, or not at all.",
        category: Category::Money,
        blocks: &[
            Step("Business info → Tax: tick Enable automatic tax calculation, then set the rate and its name (VAT, GST, Sales Tax...)."),
            Text("On each invoice or quote, the Tax tick on a line decides whether that line is taxed. Untick it for items without tax; they're marked \"(no VAT)\" (or your tax name) on the PDF."),
            Text("You can still change the tax amount by hand on each document."),
            Text("Don't charge tax? Leave it switched off: documents then show no tax at all."),
        ],
    },
    Topic {
        title: "Costs and profit",
        summary: "Record what things cost you, to see your real profit.",
        category: Category::Money,
        blocks: &[
            Step("On Products & services, fill in Your cost for each product (what you pay for it)."),
            Step("On an invoice or quote, Show costs adds a cost column and shows the profit. It's off by default, in case a client is looking at your screen."),
            Text("Costs are never printed on documents. Reports → Profit per month uses them."),
            Text("Sales with no cost are lines without a cost: they count as pure profit, so the real profit is lower by what they cost you."),
        ],
    },
    Topic {
        title: "Reports and exports",
        summary: "Revenue, profit, who owes you, and spreadsheets.",
        category: Category::Money,
        blocks: &[
            Text("Choose a period at the top right (this year, last month, your own dates...)."),
            Row("Revenue per month", "Invoiced (sent invoices only), credited and received."),
            Row("Profit per month", "Sales less costs, before tax."),
            Row("Outstanding per client", "What each client owes now, by how late it is."),
            Text("Export CSV saves a report as a spreadsheet file that opens in Excel or Google Sheets. Export data saves every invoice, payment or credit note in the period."),
            Text("Draft invoices aren't counted anywhere: they haven't been sent."),
        ],
    },
    Topic {
        title: "Document numbers",
        summary: "How invoices, quotes and credit notes are numbered.",
        category: Category::Money,
        blocks: &[
            Text("New documents are numbered in order: INV-0001, INV-0002... (QUO- for quotes, CN- for credit notes)."),
            Step("To change the prefix or start from another number, go to Business info → Document numbering."),
            Text("Numbers already used are skipped, never used twice, so you can type your own number on a document without causing a clash later."),
        ],
    },
    // ---------------- Email, data & safety ----------------
    Topic {
        title: "Email settings (SMTP)",
        summary: "Connect your email account so the app can send documents.",
        category: Category::Data,
        blocks: &[
            Text("The app sends email through your own email account. Business info → Email (SMTP) settings needs these details from your email provider:"),
            Row("SMTP host", "e.g. smtp.gmail.com, smtp.office365.com"),
            Row("SMTP port", "587 (usually), or 465"),
            Row("Secure connection", "No (STARTTLS) for 587, Yes (SSL/TLS) for 465"),
            Row("Username", "usually your full email address"),
            Row("Password", "your email password, or an app password"),
            Step("Click Send a test email: it goes to the From address. If it arrives, click Save."),
            Warning("Gmail and Outlook need an app password (made in your Google or Microsoft account's security settings), not your normal password."),
        ],
    },
    Topic {
        title: "Backups and restoring",
        summary: "Daily backups, and how to go back to one.",
        category: Category::Data,
        blocks: &[
            Text("A backup is made automatically once a day while the app is open, and the newest 14 are kept. Settings → Backups → Back up now makes one straight away."),
            Step("To go back to a backup: Settings → Backups → Restore... next to it, then type the login (or recovery key) from when it was made."),
            Text("Before restoring, the app backs up your data as it is now, so a restore can be undone."),
            Text("For extra safety, copy the backups folder (Open backups folder) to a USB stick or cloud storage now and then."),
            Warning("Backups are encrypted like your data: they open only with the login or recovery key in use when they were made."),
        ],
    },
    Topic {
        title: "Where your data is kept",
        summary: "The files the app uses, and moving to a new PC.",
        category: Category::Data,
        blocks: &[
            Text("Everything is in one folder (Settings → Security → Data folder → Open):"),
            Code("%APPDATA%\\DN Invoicing"),
            Row("invoicing.dninv", "your data, encrypted"),
            Row("uploads", "your logo, background and product pictures"),
            Row("backups", "the daily backups"),
            Row("settings.json", "app settings such as auto-lock (nothing secret)"),
            Step("Moving to a new PC: close the app, copy the whole DN Invoicing folder to the same place on the new PC, put DNInvoicing.exe on the new PC too, start it and log in as usual."),
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_category_has_topics_and_search_works() {
        for c in Category::ALL {
            assert!(TOPICS.iter().any(|t| t.category == c));
        }
        let hits: Vec<_> = TOPICS.iter().filter(|t| t.matches("deposit")).map(|t| t.title).collect();
        assert!(hits.contains(&"Quotes, deposits and the final invoice"));
        assert!(TOPICS.iter().any(|t| t.matches("app password")));
        assert!(TOPICS.iter().any(|t| t.matches("RECOVERY KEY")));
        assert!(!TOPICS.iter().any(|t| t.matches("zzzz-nothing")));
    }

    #[test]
    fn titles_are_unique() {
        let mut titles: Vec<_> = TOPICS.iter().map(|t| t.title).collect();
        titles.sort();
        titles.dedup();
        assert_eq!(titles.len(), TOPICS.len());
    }
}
