# Query sales from JavaScript or TypeScript

In this tutorial, call two La queries from Node.js: list recent sales, then fetch
one sale by ID. You will use async execution, BigInt parameters, and named object
rows. JavaScript and TypeScript use the same library and query engine.

You need a working Node binding and the existing SQLite sample database,
`examples/v0.sqlite`, containing `SALES`. See
[run the binding examples](../internal/binding-examples.md) for preparation.
The application below uses the checkout's relative import, so save it alongside
`examples/` and `bindings/`. In a project that has the package installed, import
from `la-query` instead.

## 1. Describe and filter the sales

Save this complete query as `recent-sales.la`:

```la
param minimum_id: Int

type Sale = {
    SALE_ID: Int,
    CUSTOMER_ID: Int,
    AMOUNT: Float
}

table<Sale>("SALES")
|> filter(.SALE_ID >= minimum_id)
|> order_by(.SALE_ID)
```

The schema describes an existing table. `minimum_id` is a typed external value,
the filter removes earlier sale IDs, and `order_by` makes the output predictable.
SQLite sample amounts use approximate REAL storage, so `AMOUNT` is `Float`.
Filter Int IDs rather than Float amounts: the SQLite adapter currently rejects
Float comparisons it cannot implement with La's full numeric semantics.

## 2. Write a single-sale query

Save this as `sale-by-id.la`:

```la
param sale_id: Int

type Sale = {
    SALE_ID: Int,
    CUSTOMER_ID: Int,
    AMOUNT: Float
}

table<Sale>("SALES")
|> filter(.SALE_ID == sale_id)
|> limit(1)
```

The equality filter uses the supplied ID, and `limit(1)` returns at most one
row; it does not create a uniqueness constraint. Each query declares its schema
because declarations do not persist between executions.

## 3. Execute the queries asynchronously

Save this as `sales.mjs`, beside the query files:

```javascript
import { readFile } from 'node:fs/promises';
import { connect } from './bindings/node/index.mjs';

const query = await readFile('recent-sales.la', 'utf8');
const lookupQuery = await readFile('sale-by-id.la', 'utf8');

function formatRow(row) {
  const amount = row.AMOUNT;
  if (typeof amount !== 'number') throw new TypeError('Expected AMOUNT to be a Float');
  return `${row.SALE_ID} | ${row.CUSTOMER_ID} | ${amount.toFixed(2)}`;
}

const connection = await connect('examples/v0.sqlite', { backend: 'sqlite' });
try {
  const { columns, rows } = await connection.execute(query, { minimum_id: 9n });
  console.log(columns.map(column => column.name).join(' | '));
  for (const row of rows) console.log(formatRow(row));

  const lookupId = 10n;
  const lookup = await connection.execute(lookupQuery, { sale_id: lookupId });
  const row = lookup.rows[0];
  console.log();
  console.log(`Sale with ID ${lookupId}:`, row ? formatRow(row) : 'not found');
} finally {
  await connection.close();
}
```

Use **`9n` and `10n`**, not `9` and `10`: La Int parameters require JavaScript
BigInt. JavaScript Number binds as La Float. Parameter values are bound separately
from query source and SQL, not substituted into either string.

Each `execute()` returns a promise of buffered rows and column metadata. Query
execution runs off the JavaScript event loop, while result conversion happens
back on that thread. `finally` releases the connection even if a query fails.
There is no Python-style cursor: read the object rows in `result.rows` directly.

## 4. Check the result

Run from the directory containing the query files and `examples/`:

```sh
node sales.mjs
```

The output matches the Python tutorial:

```text
SALE_ID | CUSTOMER_ID | AMOUNT
9 | 2 | 31.00
10 | 1 | 3.50
11 | 5 | 12.00

Sale with ID 10: 10 | 1 | 3.50
```

IDs remain BigInt internally; formatting them as text does not narrow them to
Number. Amounts remain approximate numbers, even when displayed to two decimal
places. An unmatched ID produces an empty `rows` array, so `rows[0]` is `undefined`.

Try binding `minimum_id: 10n`: the first table now starts at sale 10. Try changing
it to `10` without the `n`: the query rejects the mismatched Float parameter.

## 5. Use the same API from TypeScript

For a TypeScript application, keep the same query files and connection calls.
Import the row type and annotate the formatting function:

```typescript
import { connect, type Row } from './bindings/node/index.js';

function formatRow(row: Row): string {
  const amount = row.AMOUNT;
  if (typeof amount !== 'number') throw new TypeError('Expected AMOUNT to be a Float');
  return `${row.SALE_ID} | ${row.CUSTOMER_ID} | ${amount.toFixed(2)}`;
}
```

`Row` describes supported field values, not a row shape inferred from La source.
The type guard narrows `AMOUNT` to Number before calling `toFixed`. The complete
[`typescript_bindings.ts`](../../examples/typescript_bindings.ts) example shows
this with both queries.

## Next steps

- [Bind application values safely](../how-to/bind-query-parameters.md).
- [Fetch results and handle errors](../how-to/handle-binding-results.md).
- [JavaScript/TypeScript API reference](../reference/javascript.md).
- [Python version of this tutorial](query-from-python.md).
