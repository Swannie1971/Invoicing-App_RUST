// Runs the original Invoicing App's report code on a COPY of a database, for comparison with
// DN Invoicing's (crates/inv-infra/examples/reports_dump.rs). Writes JSON to stdout.
//
//   bun tools/js-reports.mjs <copy of invoicing.db> <from> <to> <as-of> [path\to\Invoice WebApp]
//
// The copy is put in a throwaway data folder (INVOICING_DATA_DIR); the original is never opened.
import fs from 'fs';
import os from 'os';
import path from 'path';
import { pathToFileURL } from 'url';

const [db, from, to, asOf] = process.argv.slice(2, 6);
const ref = path.resolve(process.argv[6] || path.join('..', 'Invoice WebApp'));
const root = fs.mkdtempSync(path.join(os.tmpdir(), 'inv-reports-'));
fs.mkdirSync(path.join(root, 'data'));
fs.copyFileSync(db, path.join(root, 'data', 'invoicing.db'));
process.env.INVOICING_DATA_DIR = root;

const r = await import(pathToFileURL(path.join(ref, 'src', 'reports.js')).href);
const out = {
  revenue: r.revenueByMonth(from, to),
  profit: r.profitByMonth(from, to),
  outstanding: r.outstandingByClient(asOf),
};
console.log(JSON.stringify(out));
