// Run from the repository root (Node.js 24, or 22.18+ with type stripping):
//   npm --prefix bindings/node install
//   npm --prefix bindings/node run build:sqlite
//   node examples/typescript_bindings.ts
// Requires Rust/Cargo and a C toolchain; only SQLite is built.
// Uses examples/v0.sqlite, created by examples/setup_example_dbs.py --sqlite-only.
// No schema/data setup is performed. SQLite AMOUNT values are approximate Float.

import { existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { connect, type QueryResult, type Row } from '../bindings/node/index.js';

const database = fileURLToPath(new URL('./v0.sqlite', import.meta.url));
if (!existsSync(database)) throw new Error(`Expected the existing example database: ${database}`);

const query = `
param minimum_id: Int
type Sale = { SALE_ID: Int, CUSTOMER_ID: Int, AMOUNT: Float }

table<Sale>("SALES")
|> filter(.SALE_ID >= minimum_id)
|> order_by(.SALE_ID)
`;

const lookupQuery = `
param sale_id: Int
type Sale = { SALE_ID: Int, CUSTOMER_ID: Int, AMOUNT: Float }

table<Sale>("SALES")
|> filter(.SALE_ID == sale_id)
|> limit(1)
`;

function formatRow(row: Row): string {
  const amount = row.AMOUNT;
  if (typeof amount !== 'number') throw new TypeError('Expected AMOUNT to be a Float');
  // Format for display only; IDs remain bigint and AMOUNT remains number.
  return `${row.SALE_ID} | ${row.CUSTOMER_ID} | ${amount.toFixed(2)}`;
}

const connection = await connect(database, { backend: 'sqlite' });
try {
  const result: QueryResult = await connection.execute(query, { minimum_id: 9n });
  console.log(result.columns.map(column => column.name).join(' | '));
  for (const row of result.rows) {
    console.log(formatRow(row));
  }

  // Each execute is independent, so the lookup declares its schema again.
  const lookupId = 10n;
  const lookup = await connection.execute(lookupQuery, { sale_id: lookupId });
  const row = lookup.rows[0];
  console.log();
  console.log(`Sale with ID ${lookupId}:`, row ? formatRow(row) : 'not found');
} finally {
  await connection.close();
}

// Expected output:
// SALE_ID | CUSTOMER_ID | AMOUNT
// 9 | 2 | 31.00
// 10 | 1 | 3.50
// 11 | 5 | 12.00
//
// Sale with ID 10: 10 | 1 | 3.50
