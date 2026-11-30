// Records the exact schema the original Invoicing App creates on a fresh database
// (crates/inv-infra/tests/fixtures/reference_schema.json), so DN Invoicing's setup can be
// checked against it. Runs the reference's own setupDatabase() in a throwaway data folder.
//
//   bun tools/js-schema.mjs [path\to\Invoice WebApp]
import fs from 'fs';
import os from 'os';
import path from 'path';
import { pathToFileURL } from 'url';

const ref = path.resolve(process.argv[2] || path.join('..', 'Invoice WebApp'));
const dataRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'inv-schema-'));
process.env.INVOICING_DATA_DIR = dataRoot;

const { setupDatabase } = await import(pathToFileURL(path.join(ref, 'src', 'database', 'sqlite-setup.js')).href);
const { db } = await import(pathToFileURL(path.join(ref, 'src', 'database', 'sqlite-config.js')).href);
setupDatabase({ quiet: true });

const tables = db.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name").all();
const schema = {};
for (const { name } of tables) {
  schema[name] = db.prepare(`PRAGMA table_info(${name})`).all()
    .map(c => ({ name: c.name, type: c.type, notnull: c.notnull, default: c.dflt_value, pk: c.pk }));
}
const business = db.prepare('SELECT * FROM business_info WHERE id = 1').get();
db.close();

const file = path.join('crates', 'inv-infra', 'tests', 'fixtures', 'reference_schema.json');
fs.mkdirSync(path.dirname(file), { recursive: true });
fs.writeFileSync(file, JSON.stringify({ schema, business }, null, 1));
console.log(`Wrote ${file}: ${Object.keys(schema).length} tables`);
// Windows may still hold the file for a moment; the temp folder is only a leftover then
try { fs.rmSync(dataRoot, { recursive: true, force: true }); } catch { }
