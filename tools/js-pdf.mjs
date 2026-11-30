// Renders the sample documents in tools/pdf-sample/cases.json with the original Invoicing
// App's own PDF code, for side-by-side comparison with DN Invoicing's (see tools/compare-pdfs.py).
//
//   bun tools/js-pdf.mjs <out dir> [path\to\Invoice WebApp]
//
// The reference runs against a throwaway data folder inside <out dir> (INVOICING_DATA_DIR), so
// its real database and files are never opened.
import fs from 'fs';
import path from 'path';
import { pathToFileURL } from 'url';
import { Database } from 'bun:sqlite';

const out = path.resolve(process.argv[2] || 'pdf-compare');
const ref = path.resolve(process.argv[3] || path.join('..', 'Invoice WebApp'));
const sampleDir = path.resolve('tools', 'pdf-sample');
const sample = JSON.parse(fs.readFileSync(path.join(sampleDir, 'cases.json'), 'utf8'));

const dataRoot = path.join(out, 'reference-data');
fs.rmSync(dataRoot, { recursive: true, force: true });
fs.mkdirSync(path.join(dataRoot, 'data'), { recursive: true });
fs.mkdirSync(path.join(dataRoot, 'uploads'), { recursive: true });
for (const file of ['background.png', 'logo.png', ...Object.values(sample.pictures)]) {
  fs.copyFileSync(path.join(sampleDir, file), path.join(dataRoot, 'uploads', file));
}
const db = new Database(path.join(dataRoot, 'data', 'invoicing.db'));
db.exec('CREATE TABLE business_info (date_format TEXT); CREATE TABLE services (id TEXT, image TEXT);');
db.prepare('INSERT INTO business_info VALUES (?)').run(sample.business.date_format);
for (const [id, file] of Object.entries(sample.pictures)) db.prepare('INSERT INTO services VALUES (?, ?)').run(id, `/uploads/${file}`);
db.close();
process.env.INVOICING_DATA_DIR = dataRoot;

const load = (p) => import(pathToFileURL(path.join(ref, p)).href);
const { InvoiceGenerator } = await load('src/services/InvoiceGenerator.js');
const { normaliseItems } = await load('src/lineItems.js');
const generator = new InvoiceGenerator();

for (const c of sample.cases) {
  const items = normaliseItems(c.doc.items);
  const subtotal = items.reduce((s, i) => s + i.amount, 0);
  const tax = parseFloat((items.filter(i => i.taxable).reduce((s, i) => s + i.amount, 0) * 15 / 100).toFixed(2));
  const doc = { ...c.doc, items, subtotal, tax, total: subtotal + tax, invoiceNumber: c.doc.number };
  const business = { ...sample.business, logo: '/uploads/logo.png', background: c.background ? '/uploads/background.png' : null };
  let file;
  if (c.kind === 'invoice') file = await generator.generate(doc, sample.client, business, c.payment);
  else if (c.kind === 'quote') file = await generator.generateQuote({ ...doc, quoteNumber: doc.number, validUntil: doc.dueDate }, sample.client, business);
  else file = await generator.generateCreditNote({ ...doc, creditNumber: doc.number, invoiceNumber: c.forInvoice, reason: doc.notes }, sample.client, business);
  fs.copyFileSync(file, path.join(out, `${c.name}.reference.pdf`));
  console.log(`${c.name}.reference.pdf`);
}

// Statement and price check. They print today's date, so render both apps on the same day.
const { StatementGenerator } = await load('src/services/StatementGenerator.js');
const { PriceCheckGenerator } = await load('src/services/PriceCheckGenerator.js');
const business = { ...sample.business, logo: '/uploads/logo.png', background: null };
const st = sample.statement;
const statementFile = await new StatementGenerator().generate(
  { ...sample.client, id: 'c1' },
  st.invoices.map(i => ({ ...i, invoiceNumber: i.number })),
  st.payments.map(p => ({ ...p, paymentMethod: p.method })),
  business,
  st.creditNotes.map(n => ({ ...n, creditNumber: n.number }))
);
fs.copyFileSync(statementFile, path.join(out, 'statement.reference.pdf'));
const backgroundStatement = await new StatementGenerator().generate(
  { ...sample.client, id: 'c1', address: '' },
  st.invoices.slice(0, 3).map(i => ({ ...i, invoiceNumber: i.number })),
  [], { ...business, background: '/uploads/background.png' }, []
);
fs.copyFileSync(backgroundStatement, path.join(out, 'statement-background.reference.pdf'));
const priceFile = await new PriceCheckGenerator().generate(sample.priceCheck, business);
fs.copyFileSync(priceFile, path.join(out, 'price-check.reference.pdf'));
console.log('statement.reference.pdf, statement-background.reference.pdf, price-check.reference.pdf');
