// Generates crates/inv-core/tests/fixtures/js_reference.json: thousands of cases worked out by
// the original Invoicing App's own JavaScript, so the Rust port can be checked against it.
//
// Run from this repo's root, with the reference app checked out next to it:
//   bun tools/js-fixtures.mjs [path\to\Invoice WebApp]
//
// normaliseItems is imported from the reference itself. The money formulas from server.js and
// public/app.js can't be imported (they need the database or a browser), so they are copied
// here verbatim; keep them in step with the reference if it changes.
import fs from 'fs';
import path from 'path';
import { pathToFileURL } from 'url';

const ref = process.argv[2] || path.resolve('..', 'Invoice WebApp');
const { normaliseItems } = await import(pathToFileURL(path.join(ref, 'src', 'lineItems.js')).href);

// Deterministic random numbers (mulberry32), so the file only changes when the rules do.
let seed = 20261130;
function rand() {
  seed |= 0; seed = (seed + 0x6D2B79F5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
}
const pick = (list) => list[Math.floor(rand() * list.length)];
const money = (max) => Math.round(rand() * max * 100) / 100;
const qty = () => pick([1, 1, 2, 3, 0.5, 1.5, 2.25, 7.5, 10, 12, 0.33, Math.round(rand() * 2000) / 100]);
const percent = () => pick([5, 10, 12.5, 15, 33.33, 50, 2.75, Math.round(rand() * 10000) / 100]);

// --- verbatim from the reference
const roundCents = (amount) => Math.round((amount || 0) * 100) / 100; // server.js
const roundMoney = (amount) => Math.round(amount * 100) / 100; // app.js

function randomItems() {
  const items = [];
  const n = 1 + Math.floor(rand() * 5);
  for (let i = 0; i < n; i++) {
    items.push({ description: `Item ${i}`, quantity: qty(), rate: money(pick([10, 100, 2000])), taxable: rand() < 0.75 });
  }
  if (rand() < 0.5) {
    items.push(rand() < 0.5
      ? { description: 'Discount', isDiscount: true, discountPercent: percent(), taxable: rand() < 0.75 }
      : { description: 'Discount', isDiscount: true, discountPercent: null, rate: money(50), taxable: rand() < 0.75 });
  }
  return items;
}

const sum = (lines) => lines.reduce((s, l) => s + l.amount, 0);
const taxableSum = (lines) => lines.filter(l => l.taxable).reduce((s, l) => s + l.amount, 0);

const out = { rounding: [], lines: [], deposits: [], credits: [], months: [] };

// Rounding: Math.round(x * 100) / 100 and toFixed(2)
const specials = [0.125, 0.375, -0.125, 1.005, 2.675, 49.995, 1.125, 10.625, 0.0049, -0.004, 1e-7, 123456.785];
for (let i = 0; i < 2000; i++) {
  const x = i < specials.length ? specials[i] : (rand() - 0.2) * pick([1, 10, 1000, 100000]) / pick([1, 3, 7, 8, 16]);
  out.rounding.push({ x, cents: roundCents(x), fixed: x.toFixed(2) });
}

// Lines, totals and auto tax (calculateInvoiceTotal: (taxable * rate) / 100, then toFixed(2))
for (let i = 0; i < 600; i++) {
  const items = randomItems();
  const taxRate = pick([15, 8.25, 7, 10, 0]);
  const lines = normaliseItems(items);
  const tax = parseFloat(((taxableSum(lines) * taxRate) / 100).toFixed(2));
  out.lines.push({ items, taxRate, lines: lines.map(l => ({ amount: l.amount, rate: l.rate, discountPercent: l.discountPercent })), subtotal: sum(lines), tax, total: sum(lines) + tax });
}

// Deposits and final invoices (server.js POST /api/quotes/:id/convert)
for (let i = 0; i < 600; i++) {
  const lines = normaliseItems(randomItems());
  const subtotal = sum(lines);
  if (subtotal <= 0) continue;
  const tax = parseFloat(((taxableSum(lines) * 15) / 100).toFixed(2));
  const quote = { subtotal, tax, total: subtotal + tax };
  const usePercent = rand() < 0.5;
  const request = usePercent ? { percent: pick([10, 25, 30, 33.33, 50, 66.67, 1 + Math.floor(rand() * 98)]) } : { amount: money(quote.total) };
  let depositTotal;
  if (usePercent) depositTotal = roundCents(quote.total * request.percent / 100);
  else depositTotal = roundCents(Number(request.amount));
  if (!(depositTotal > 0) || depositTotal >= quote.total) { out.deposits.push({ lines, quote, request, error: true }); continue; }
  const dTax = quote.total > 0 ? roundCents(quote.tax * depositTotal / quote.total) : 0;
  const dSubtotal = roundCents(depositTotal - dTax);
  const finalItems = normaliseItems([...lines, { description: 'Less deposit', isDiscount: true, discountPercent: null, rate: dSubtotal, taxable: true }]);
  const fSubtotal = roundCents(quote.subtotal - dSubtotal);
  const fTax = roundCents(quote.tax - dTax);
  out.deposits.push({
    lines, quote, request,
    deposit: { subtotal: dSubtotal, tax: dTax, total: depositTotal },
    final: { lessDeposit: finalItems[finalItems.length - 1].amount, subtotal: fSubtotal, tax: fTax, total: roundCents(fSubtotal + fTax) }
  });
}

// Credit notes: full credit after earlier credits (fullCreditLines) and the Part form's tax
// (calculateCreditTotal)
for (let i = 0; i < 600; i++) {
  const lines = normaliseItems(randomItems());
  const subtotal = sum(lines);
  if (subtotal <= 0) continue;
  const taxEnabled = rand() < 0.6;
  const invTax = taxEnabled || rand() < 0.5 ? parseFloat(((taxableSum(lines) * 15) / 100).toFixed(2)) : 0;
  const invoice = { subtotal, tax: invTax, total: subtotal + invTax };
  const already = rand() < 0.5 ? 0 : money(invoice.total * 0.8);

  const creditable = Math.max(0, roundCents(invoice.total - (already || 0)));
  let full;
  if (roundCents(already) <= 0) {
    full = { subtotal: roundCents(invoice.subtotal), tax: roundCents(invoice.tax) };
  } else {
    const ftax = invoice.total > 0 ? roundCents(creditable * invoice.tax / invoice.total) : 0;
    full = { subtotal: roundCents(creditable - ftax), tax: ftax };
  }

  const part = lines.filter(l => !l.isDiscount).slice(0, 1 + Math.floor(rand() * 2)).map(l => ({ ...l, quantity: l.quantity * pick([1, 0.5, 1]), amount: l.quantity * pick([1, 0.5, 1]) * l.rate }));
  const creditAvailable = Math.round((invoice.total - (already || 0)) * 100) / 100;
  const hasTax = Boolean(invoice.tax > 0 || taxEnabled);
  const partSubtotal = sum(part);
  let partTax = 0;
  if (hasTax) {
    partTax = taxEnabled
      ? roundMoney(taxableSum(part) * 15 / 100)
      : invoice.subtotal > 0 ? roundMoney(invoice.tax * partSubtotal / invoice.subtotal) : 0;
    const excess = roundMoney(partSubtotal + partTax - creditAvailable);
    if (excess > 0 && excess <= 0.02) partTax = Math.max(0, roundMoney(partTax - excess));
  }
  out.credits.push({ lines, invoice, taxEnabled, already, creditable, full, part, partTax });
}

// setMonth / setFullYear overflow (recurring schedules)
for (let i = 0; i < 400; i++) {
  const y = 2024 + Math.floor(rand() * 6), m = Math.floor(rand() * 12), d = 1 + Math.floor(rand() * 31);
  const start = new Date(y, m, 1); start.setDate(d);
  const n = 1 + Math.floor(rand() * 13);
  const iso = (dt) => `${dt.getFullYear()}-${String(dt.getMonth() + 1).padStart(2, '0')}-${String(dt.getDate()).padStart(2, '0')}`;
  const months = new Date(start); months.setMonth(months.getMonth() + n);
  const years = new Date(start); years.setFullYear(years.getFullYear() + n);
  out.months.push({ start: iso(start), n, months: iso(months), years: iso(years) });
}

const file = path.join('crates', 'inv-core', 'tests', 'fixtures', 'js_reference.json');
fs.mkdirSync(path.dirname(file), { recursive: true });
fs.writeFileSync(file, JSON.stringify(out));
console.log(`Wrote ${file}: ${Object.entries(out).map(([k, v]) => `${v.length} ${k}`).join(', ')}`);
