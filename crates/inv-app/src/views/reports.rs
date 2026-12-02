//! Reports: a period (this year, last month, custom dates...), the summary figures, revenue
//! and profit per month, what each client owes by how late it is, and CSV exports. As in the
//! original's Reports tab.

use chrono::{Datelike, NaiveDate};
use egui::{Align, Color32, Layout, RichText, Sense, Ui, pos2, vec2};
use egui_extras::{Column, TableBuilder};
use inv_core::csv::js_number;
use inv_core::dates::{format_date, iso, parse_iso};
use inv_core::money::format_currency;
use inv_infra::reports::{self, Export, Outstanding, ProfitRow, RevenueRow};
use inv_infra::store::{business, invoices};

use super::common::{EmailDialog, EmailFor, EmailResult, date_picker, notice, open_pdf, page_header, save_as, stat_card};
use crate::session::{Notice, Session};
use crate::theme;

#[derive(Clone, Copy, Default, PartialEq)]
enum Period {
    #[default]
    ThisYear,
    LastYear,
    Last12,
    ThisMonth,
    LastMonth,
    All,
    Custom,
}

impl Period {
    const ALL: [Period; 7] = [Period::ThisYear, Period::LastYear, Period::Last12, Period::ThisMonth, Period::LastMonth, Period::All, Period::Custom];

    fn label(self) -> &'static str {
        match self {
            Period::ThisYear => "This year",
            Period::LastYear => "Last year",
            Period::Last12 => "Last 12 months",
            Period::ThisMonth => "This month",
            Period::LastMonth => "Last month",
            Period::All => "All time",
            Period::Custom => "Custom dates",
        }
    }

    /// From/to for the period (as the original's `reportPresetDates`); None for "all time"
    /// (the earliest record to today) and custom dates.
    fn dates(self, today: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
        let ymd = |y: i32, m: u32, d: u32| NaiveDate::from_ymd_opt(y, m, d).unwrap_or(today);
        let (y, m) = (today.year(), today.month());
        let first_of_months_back = |back: i32| {
            let total = y * 12 + (m as i32 - 1) - back;
            ymd(total.div_euclid(12), total.rem_euclid(12) as u32 + 1, 1)
        };
        match self {
            Period::ThisYear => Some((ymd(y, 1, 1), today)),
            Period::LastYear => Some((ymd(y - 1, 1, 1), ymd(y - 1, 12, 31))),
            Period::Last12 => Some((first_of_months_back(11), today)),
            Period::ThisMonth => Some((ymd(y, m, 1), today)),
            Period::LastMonth => Some((first_of_months_back(1), ymd(y, m, 1).pred_opt().unwrap_or(today))),
            Period::All | Period::Custom => None,
        }
    }
}

struct Loaded {
    from: String,
    to: String,
    revenue: (Vec<RevenueRow>, RevenueRow),
    profit: (Vec<ProfitRow>, ProfitRow),
    outstanding: (Vec<Outstanding>, Outstanding),
    currency: String,
    date_format: String,
}

pub struct ReportsPage {
    period: Period,
    from: NaiveDate,
    to: NaiveDate,
    data: Option<Loaded>,
    email: Option<EmailDialog>,
}

impl Default for ReportsPage {
    fn default() -> Self {
        let today = chrono::Local::now().date_naive();
        let (from, to) = Period::ThisYear.dates(today).unwrap_or((today, today));
        Self { period: Period::ThisYear, from, to, data: None, email: None }
    }
}

enum Do {
    Export(Export),
    Statement(String),
    Email(String),
}

impl ReportsPage {
    pub fn refresh(&mut self) {
        self.data = None;
    }

    fn load(&mut self, session: &Session) -> Result<Loaded, String> {
        let today = chrono::Local::now().date_naive();
        if let Some((from, to)) = self.period.dates(today) {
            (self.from, self.to) = (from, to);
        }
        let db = session.db();
        let conn = db.conn();
        let run = || -> inv_infra::store::Result<Loaded> {
            let (from, to) = if self.period == Period::All { reports::range(conn, None, None, today)? } else { reports::range(conn, Some(&iso(self.from)), Some(&iso(self.to)), today)? };
            let b = business::get(conn)?;
            Ok(Loaded {
                revenue: reports::revenue(conn, &from, &to)?,
                profit: reports::profit(conn, &from, &to)?,
                outstanding: reports::outstanding(conn, today)?,
                from,
                to,
                currency: b.currency,
                date_format: b.date_format,
            })
        };
        let loaded = run().map_err(|e| e.to_string())?;
        // "All time" shows the dates it worked out
        if let (Some(f), Some(t)) = (parse_iso(&loaded.from), parse_iso(&loaded.to)) {
            (self.from, self.to) = (f, t);
        }
        Ok(loaded)
    }

    pub fn show(&mut self, ui: &mut Ui, session: &Session, notices: &mut Vec<Notice>) {
        if self.data.is_none() {
            match self.load(session) {
                Ok(d) => self.data = Some(d),
                Err(e) => notices.push(notice(format!("Couldn't make the reports: {e}"), true)),
            }
        }
        let fmt = self.data.as_ref().map(|d| d.date_format.clone()).unwrap_or_else(|| "YYYY/MM/DD".into());

        let mut changed = false;
        page_header(ui, "Reports", |ui| {
            // Right to left: the "to" date first
            if date_picker(ui, &mut self.to, "report-to", &fmt).changed() {
                self.period = Period::Custom;
                changed = true;
            }
            ui.label("to");
            if date_picker(ui, &mut self.from, "report-from", &fmt).changed() {
                self.period = Period::Custom;
                changed = true;
            }
            egui::ComboBox::from_id_salt("report-period").width(150.0).selected_text(self.period.label()).show_ui(ui, |ui| {
                for p in Period::ALL {
                    if ui.selectable_value(&mut self.period, p, p.label()).changed() {
                        changed = true;
                    }
                }
            });
        });
        if changed {
            self.refresh();
            return;
        }
        let Some(d) = &self.data else { return };
        let cur = d.currency.as_str();
        let money = |v: f64| format_currency(v, cur);

        let mut act = None;
        #[cfg_attr(not(debug_assertions), allow(unused_mut))]
        let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        // DN_SHOT_SCROLL: start scrolled down, to see the lower part in a screenshot
        #[cfg(debug_assertions)]
        if let Some(y) = std::env::var("DN_SHOT_SCROLL").ok().and_then(|v| v.parse::<f32>().ok()) {
            scroll = scroll.vertical_scroll_offset(y);
        }
        scroll.show(ui, |ui| {
            // Summary
            let (_, rev) = &d.revenue;
            let (_, pro) = &d.profit;
            let (_, owed) = &d.outstanding;
            let overdue = owed.total - owed.ageing[0];
            ui.columns(5, |c| {
                let invoiced_sub = if rev.credited > 0.0 { format!("{} after credit notes", money(rev.net_invoiced)) } else { "Sent invoices in these dates".into() };
                stat_card(&mut c[0], "Invoiced", &money(rev.invoiced), Some(&invoiced_sub));
                stat_card(&mut c[1], "Received", &money(rev.received), Some("Payments recorded in these dates"));
                stat_card(&mut c[2], "Credited", &money(rev.credited), Some("Credit notes in these dates"));
                let profit_sub = if pro.uncosted > 0.0 {
                    format!("{} margin; {} of sales have no cost", margin_text(pro.margin), money(pro.uncosted))
                } else {
                    format!("{} margin, before tax", margin_text(pro.margin))
                };
                stat_card(&mut c[3], "Profit", &money(pro.profit), Some(&profit_sub));
                let owed_sub = if overdue > 0.004 { format!("{} of it overdue", money(overdue)) } else { "Nothing overdue".into() };
                stat_card(&mut c[4], "Outstanding now", &money(owed.total), Some(&owed_sub));
            });
            ui.add_space(theme::GAP);

            // Revenue per month
            let export = card(ui, "Revenue per month", None, |ui| {
                hint(ui, "Invoiced: sent invoices, by invoice date (drafts aren't counted). Net: invoiced less credit notes. Received: payments recorded, by payment date.");
                let (months, total) = &d.revenue;
                let credits = total.credited > 0.0;
                revenue_chart(ui, months, cur, credits);
                ui.add_space(10.0);
                let mut heads = vec!["Month", "Invoiced"];
                if credits {
                    heads.extend(["Credited", "Net"]);
                }
                heads.push("Received");
                let rows: Vec<Vec<Cell>> = months
                    .iter()
                    .map(|r| (month_label(&r.month), r))
                    .chain([("Total".to_string(), total)])
                    .map(|(label, r)| {
                        let mut row = vec![Cell::text(label), Cell::money(r.invoiced, cur)];
                        if credits {
                            row.extend([Cell::money(-r.credited, cur), Cell::money(r.net_invoiced, cur)]);
                        }
                        row.push(Cell::money(r.received, cur));
                        row
                    })
                    .collect();
                table(ui, "revenue", &heads, &rows, 140.0, 130.0);
            });
            if export {
                act = Some(Do::Export(Export::Revenue));
            }

            // Profit per month
            let export = card(ui, "Profit per month", None, |ui| {
                hint(ui, "Before tax. Sales: sent invoices less credit notes. Cost: each line's quantity × its cost (from the service, or the Cost column under \"Show costs\"). Sales with no cost: lines that have no cost, so they count as pure profit - the real profit is lower by their cost.");
                let (months, total) = &d.profit;
                let uncosted = total.uncosted > 0.0;
                let mut heads = vec!["Month", "Sales", "Cost", "Profit", "Margin"];
                if uncosted {
                    heads.push("Sales with no cost");
                }
                let rows: Vec<Vec<Cell>> = months
                    .iter()
                    .map(|r| (month_label(&r.month), r))
                    .chain([("Total".to_string(), total)])
                    .map(|(label, r)| {
                        let mut profit = Cell::money(r.profit, cur);
                        if r.profit < 0.0 {
                            profit.color = theme::RED;
                        }
                        let mut row = vec![Cell::text(label), Cell::money(r.sales, cur), Cell::money(-r.cost, cur), profit, Cell::num(margin_text(r.margin))];
                        if uncosted {
                            row.push(Cell::money(r.uncosted, cur));
                        }
                        row
                    })
                    .collect();
                table(ui, "profit", &heads, &rows, 140.0, 130.0);
            });
            if export {
                act = Some(Do::Export(Export::Profit));
            }

            // Outstanding per client
            let as_at = format!("(as at {})", parse_iso(&iso(chrono::Local::now().date_naive())).map(|t| format_date(t, &d.date_format)).unwrap_or_default());
            let export = card(ui, "Outstanding per client", Some(&as_at), |ui| {
                hint(ui, "What each client still owes on sent and overdue invoices, after payments and credit notes, by how late it is.");
                outstanding_table(ui, &d.outstanding.0, &d.outstanding.1, cur, &mut act);
            });
            if export {
                act = Some(Do::Export(Export::Outstanding));
            }

            // Exports
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Export data").font(theme::strong(15.0)));
                hint(ui, "Everything dated in the period above, as a spreadsheet file (CSV) that opens in Excel or Google Sheets.");
                ui.horizontal(|ui| {
                    for (label, kind) in [("Invoices", Export::Invoices), ("Payments", Export::Payments), ("Credit notes", Export::CreditNotes)] {
                        if ui.button(label).clicked() {
                            act = Some(Do::Export(kind));
                        }
                    }
                });
            });
        });

        match act {
            None => {}
            Some(Do::Export(kind)) => {
                let today = chrono::Local::now().date_naive();
                let made = reports::export(session.db().conn(), kind, &d.from, &d.to, today);
                match made {
                    Ok((name, csv)) => match save_as(&name, csv.as_bytes(), "Spreadsheet (CSV)", "csv") {
                        Ok(Some(path)) => notices.push(notice(format!("Saved {}", path.display()), false)),
                        Ok(None) => {}
                        Err(e) => notices.push(notice(e, true)),
                    },
                    Err(e) => notices.push(notice(e.to_string(), true)),
                }
            }
            Some(Do::Statement(id)) => {
                let today = chrono::Local::now().date_naive();
                let mut db = session.db();
                let _ = db.write(|tx| invoices::mark_overdue(tx, today));
                if let Err(e) = inv_infra::documents::statement(db.conn(), &session.dir, &id, today).map_err(|e| e.to_string()).and_then(|pdf| open_pdf(&pdf)) {
                    notices.push(notice(e, true));
                }
            }
            Some(Do::Email(id)) => match EmailDialog::open(session, "Email statement", EmailFor::Statement { client_id: id }) {
                Ok(dialog) => self.email = Some(dialog),
                Err(e) => notices.push(notice(e, true)),
            },
        }

        if let Some(email) = &mut self.email {
            match email.show(ui, session) {
                EmailResult::Open => {}
                EmailResult::Closed => self.email = None,
                EmailResult::Sent(message) => {
                    notices.push(notice(message, false));
                    self.email = None;
                }
            }
        }
    }
}

fn margin_text(margin: Option<f64>) -> String {
    margin.map(|m| format!("{}%", js_number(m))).unwrap_or_else(|| "-".into())
}

/// "2026-03" -> "Mar 2026"
fn month_label(month: &str) -> String {
    parse_iso(&format!("{month}-01")).map(|d| d.format("%b %Y").to_string()).unwrap_or_else(|| month.to_string())
}

fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).small().color(theme::MUTED));
    ui.add_space(6.0);
}

/// A report card: title (and a note beside it), an "Export CSV" button, and the contents.
/// True when "Export CSV" was clicked.
fn card(ui: &mut Ui, title: &str, note: Option<&str>, contents: impl FnOnce(&mut Ui)) -> bool {
    let mut export = false;
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).font(theme::strong(15.0)));
            if let Some(n) = note {
                ui.label(RichText::new(n).color(theme::MUTED));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                export = ui.small_button("Export CSV").clicked();
            });
        });
        contents(ui);
    });
    ui.add_space(theme::GAP);
    export
}

struct Cell {
    text: String,
    right: bool,
    color: Color32,
}

impl Cell {
    fn text(s: impl Into<String>) -> Self {
        Self { text: s.into(), right: false, color: theme::TEXT }
    }
    fn num(s: impl Into<String>) -> Self {
        Self { text: s.into(), right: true, color: theme::TEXT }
    }
    /// Zero amounts are greyed, as in the original.
    fn money(v: f64, currency: &str) -> Self {
        Self { text: format_currency(v, currency), right: true, color: if v.abs() < 0.005 { theme::FAINT } else { theme::TEXT } }
    }
}

fn cell(ui: &mut Ui, c: &Cell, bold: bool) {
    let text = if bold { RichText::new(&c.text).font(theme::strong(14.0)) } else { RichText::new(&c.text) }.color(c.color);
    let layout = if c.right { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) };
    ui.with_layout(layout, |ui| ui.label(text));
}

/// A plain report table; the last row is the total (in bold).
fn table(ui: &mut Ui, id: &str, heads: &[&str], rows: &[Vec<Cell>], first: f32, others: f32) {
    ui.push_id(id, |ui| {
        let mut t = TableBuilder::new(ui).striped(true).vscroll(false).column(Column::exact(first));
        for _ in 1..heads.len() {
            t = t.column(Column::exact(others));
        }
        t.column(Column::remainder())
            .header(26.0, |mut h| {
                for (i, title) in heads.iter().enumerate() {
                    h.col(|ui| {
                        let t = RichText::new(title.to_uppercase()).font(theme::strong(11.0)).color(theme::FAINT);
                        let layout = if i == 0 { Layout::left_to_right(Align::Center) } else { Layout::right_to_left(Align::Center) };
                        ui.with_layout(layout, |ui| ui.label(t));
                    });
                }
                h.col(|_| {});
            })
            .body(|body| {
                body.rows(28.0, rows.len(), |mut row| {
                    let i = row.index();
                    let bold = i + 1 == rows.len();
                    for c in &rows[i] {
                        row.col(|ui| cell(ui, c, bold));
                    }
                    row.col(|_| {});
                });
            });
    });
}

fn outstanding_table(ui: &mut Ui, list: &[Outstanding], total: &Outstanding, cur: &str, act: &mut Option<Do>) {
    if list.is_empty() {
        ui.label(RichText::new("Nothing outstanding").font(theme::strong(14.0)));
        ui.label(RichText::new("Every sent invoice has been paid or credited.").color(theme::MUTED));
        return;
    }
    const HEADS: [&str; 5] = ["Not yet due", "1-30 days", "31-60 days", "61-90 days", "90+ days"];
    ui.push_id("outstanding", |ui| {
        TableBuilder::new(ui)
            .striped(true)
            .vscroll(false)
            .column(Column::remainder().at_least(110.0).clip(true))
            .column(Column::exact(60.0))
            .columns(Column::exact(84.0), 5)
            .column(Column::exact(96.0))
            .column(Column::exact(160.0))
            .header(26.0, |mut h| {
                h.col(|ui| {
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.label(RichText::new("CLIENT").font(theme::strong(11.0)).color(theme::FAINT)));
                });
                for t in ["INVOICES"].into_iter().chain(HEADS).chain(["TOTAL OWED"]) {
                    h.col(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(t.to_uppercase()).font(theme::strong(11.0)).color(theme::FAINT)));
                    });
                }
                h.col(|_| {});
            })
            .body(|body| {
                let heights = list.iter().map(|c| if c.company.is_empty() { 34.0 } else { 46.0 }).chain([30.0]);
                body.heterogeneous_rows(heights, |mut row| {
                    let i = row.index();
                    let (c, is_total) = match list.get(i) {
                        Some(c) => (c, false),
                        None => (total, true),
                    };
                    row.col(|ui| {
                        if is_total {
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.label(RichText::new("Total").font(theme::strong(14.0))));
                        } else if c.company.is_empty() {
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.label(&c.name));
                        } else {
                            ui.vertical(|ui| {
                                ui.add_space(4.0);
                                ui.label(&c.name);
                                ui.label(RichText::new(&c.company).small().color(theme::MUTED));
                            });
                        }
                    });
                    row.col(|ui| cell(ui, &Cell::num(c.invoices.to_string()), is_total));
                    for (b, v) in c.ageing.iter().enumerate() {
                        let mut m = Cell::money(*v, cur);
                        if b > 0 && *v > 0.0 && !is_total {
                            m.color = theme::RED;
                        }
                        row.col(|ui| cell(ui, &m, is_total));
                    }
                    row.col(|ui| cell(ui, &Cell::money(c.total, cur), is_total));
                    row.col(|ui| {
                        if !is_total {
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                if ui.small_button("Statement").on_hover_text("Open the client's statement").clicked() {
                                    *act = Some(Do::Statement(c.client_id.clone()));
                                }
                                if ui.small_button("Email").on_hover_text("Email the statement to the client").clicked() {
                                    *act = Some(Do::Email(c.client_id.clone()));
                                }
                            });
                        }
                    });
                });
            });
    });
}

/// Bars per month: invoiced (net of credit notes) and received, with the amounts on hover.
fn revenue_chart(ui: &mut Ui, months: &[RevenueRow], cur: &str, credits: bool) {
    const INVOICED: Color32 = theme::BLUE;
    const RECEIVED: Color32 = theme::GREEN;
    ui.horizontal(|ui| {
        for (color, label) in [(INVOICED, if credits { "Invoiced (net)" } else { "Invoiced" }), (RECEIVED, "Received")] {
            let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
            ui.painter().rect_filled(r, 3.0, color);
            ui.label(RichText::new(label).color(theme::MUTED));
            ui.add_space(10.0);
        }
    });
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 230.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let plot = egui::Rect::from_min_max(pos2(rect.left() + 78.0, rect.top() + 8.0), pos2(rect.right() - 8.0, rect.bottom() - 24.0));
    let top = nice_ceiling(months.iter().flat_map(|r| [r.net_invoiced, r.received]).fold(0.0, f64::max));
    let font = egui::FontId::proportional(11.5);
    for i in 0..=4 {
        let y = plot.bottom() - plot.height() * i as f32 / 4.0;
        painter.line_segment([pos2(plot.left(), y), pos2(plot.right(), y)], egui::Stroke::new(1.0, theme::BORDER));
        let v = top * i as f64 / 4.0;
        let text = format_currency(v, cur);
        painter.text(pos2(plot.left() - 8.0, y), egui::Align2::RIGHT_CENTER, text.strip_suffix(".00").unwrap_or(&text), font.clone(), theme::MUTED);
    }
    if months.is_empty() {
        return;
    }
    let slot = plot.width() / months.len() as f32;
    let bar = (slot * 0.32).min(26.0);
    let height = |v: f64| (v.max(0.0) / top) as f32 * plot.height();
    let hovered = resp.hover_pos().filter(|p| plot.x_range().contains(p.x)).map(|p| (((p.x - plot.left()) / slot) as usize).min(months.len() - 1));
    let every = ((months.len() as f32 * 64.0 / plot.width()).ceil() as usize).max(1);
    for (i, r) in months.iter().enumerate() {
        let mid = plot.left() + slot * (i as f32 + 0.5);
        if hovered == Some(i) {
            painter.rect_filled(egui::Rect::from_min_max(pos2(mid - slot / 2.0, plot.top()), pos2(mid + slot / 2.0, plot.bottom())), 4.0, theme::CARD_HOVER);
        }
        for (x0, v, color) in [(mid - bar - 1.0, r.net_invoiced, INVOICED), (mid + 1.0, r.received, RECEIVED)] {
            let h = height(v);
            if h > 0.0 {
                let bar_rect = egui::Rect::from_min_max(pos2(x0, plot.bottom() - h), pos2(x0 + bar, plot.bottom()));
                painter.rect_filled(bar_rect, egui::CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, color);
            }
        }
        if i % every == 0 {
            painter.text(pos2(mid, plot.bottom() + 6.0), egui::Align2::CENTER_TOP, month_label(&r.month), font.clone(), theme::MUTED);
        }
    }
    if let Some(i) = hovered {
        let r = &months[i];
        resp.on_hover_ui_at_pointer(|ui| {
            ui.label(RichText::new(month_label(&r.month)).font(theme::strong(13.0)));
            ui.label(format!("{}: {}", if credits { "Invoiced (net)" } else { "Invoiced" }, format_currency(r.net_invoiced, cur)));
            ui.label(format!("Received: {}", format_currency(r.received, cur)));
        });
    }
}

/// A round number at or above `max` for the top of the chart (1, 2, 2.5 or 5 x 10^n).
fn nice_ceiling(max: f64) -> f64 {
    if !(max > 0.0) {
        return 100.0;
    }
    let p = 10f64.powf(max.log10().floor());
    [1.0, 2.0, 2.5, 5.0, 10.0].into_iter().map(|m| m * p).find(|v| *v >= max).unwrap_or(10.0 * p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn period_dates_match_the_original() {
        let today = d(2026, 1, 15);
        assert_eq!(Period::ThisYear.dates(today), Some((d(2026, 1, 1), today)));
        assert_eq!(Period::LastYear.dates(today), Some((d(2025, 1, 1), d(2025, 12, 31))));
        // new Date(year, month - 11, 1): February of last year
        assert_eq!(Period::Last12.dates(today), Some((d(2025, 2, 1), today)));
        assert_eq!(Period::ThisMonth.dates(today), Some((d(2026, 1, 1), today)));
        assert_eq!(Period::LastMonth.dates(today), Some((d(2025, 12, 1), d(2025, 12, 31))));
        assert_eq!(Period::LastMonth.dates(d(2024, 3, 31)), Some((d(2024, 2, 1), d(2024, 2, 29))));
        assert_eq!(Period::Last12.dates(d(2026, 12, 2)), Some((d(2026, 1, 1), d(2026, 12, 2))));
        assert_eq!(Period::All.dates(today), None);
    }

    #[test]
    fn labels_and_chart_scale() {
        assert_eq!(month_label("2026-03"), "Mar 2026");
        assert_eq!(margin_text(Some(42.5)), "42.5%");
        assert_eq!(margin_text(Some(100.0)), "100%");
        assert_eq!(margin_text(None), "-");
        assert_eq!(nice_ceiling(2137.44), 2500.0);
        assert_eq!(nice_ceiling(0.0), 100.0);
        assert_eq!(nice_ceiling(10.0), 10.0);
    }
}
