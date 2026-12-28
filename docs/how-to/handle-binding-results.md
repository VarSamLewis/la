# Fetch results and handle errors

Use these recipes to read bound La query results, distinguish a missing row from
a failed query, and release database connections. The examples use
`recent-sales.la` and `sale-by-id.la` from the
[Python](../tutorial/query-from-python.md) or [Node](../tutorial/query-from-node.md)
tutorial, and an existing SQLite sales database.
Complete snippets use checkout-relative Node imports; use `la-query` instead
when the package is installed in another project.

## Fetch one row and handle a missing ID

Python returns a tuple or `None`:

```python
from pathlib import Path
import la

source = Path("sale-by-id.la").read_text()
with la.connect("examples/v0.sqlite", backend="sqlite") as connection:
    row = connection.execute(source, {"sale_id": 999}).fetchone()
    if row is None:
        print("Sale not found")
    else:
        sale_id, customer_id, amount = row
        print(sale_id, customer_id, amount)
```

Node returns a buffered array of object rows; its first entry is `undefined`
when no row matches:

```javascript
import { readFile } from 'node:fs/promises';
import { connect } from './bindings/node/index.mjs';

const source = await readFile('sale-by-id.la', 'utf8');
const connection = await connect('examples/v0.sqlite', { backend: 'sqlite' });
try {
  const { rows } = await connection.execute(source, { sale_id: 999n });
  const row = rows[0];
  if (row === undefined) console.log('Sale not found');
  else console.log(row.SALE_ID, row.CUSTOMER_ID, row.AMOUNT);
} finally {
  await connection.close();
}
```

Both snippets print `Sale not found` with the sample database. An empty result
is successful execution, not an exception. Do not turn every query error into a
"not found" response: a missing table or invalid parameter requires a different
application response.

## Consume several rows

With an open Python connection and `source` containing `recent-sales.la`:

```python
cursor = connection.execute(source, {"minimum_id": 9})
cursor.arraysize = 2
batch = cursor.fetchmany()
remaining = cursor.fetchall()
print(len(batch), len(remaining))  # 2 1 with the sample data
```

Alternatively, iterate the cursor directly. Fetching consumes the remaining
buffer: an exhausted `fetchone()` returns `None`, and exhausted `fetchmany()` or
`fetchall()` returns `[]`. Executing another query on the same cursor discards
its previous results, including when the new execution fails.

With a Node connection and the same query source:

```javascript
const { columns, rows } = await connection.execute(source, { minimum_id: 9n });
console.log(columns.map(column => column.name));
for (const row of rows) console.log(row.SALE_ID);
```

Node has no cursor/fetch API in this version. Both bindings fully buffer database
results during execution; Python `fetchmany()` and Node array iteration are not
database streaming. Use a La projection/filter/limit to bound returned data when
appropriate. Column metadata is present even for zero matching rows.

## Preserve types when formatting or serializing

Python tuples contain native `int`, `float`, `bool`, `str`, and nullable `None`
values. Exact Decimal results use `decimal.Decimal` on supporting backends.
Node object rows contain `bigint` for Int, `number` for Float, and exact strings
for Decimal. Metadata distinguishes a Decimal string from a String result.

For JSON output from Node, explicitly encode BigInt as strings instead of
converting it to a potentially lossy Number:

```javascript
const json = JSON.stringify(rows, (_key, value) =>
  typeof value === 'bigint' ? value.toString() : value
);
```

Consumers must know which fields represent integers; this recipe does not
provide a tagged round-trip format. Formatting Float amounts with `.2f` in
Python or `toFixed(2)` in Node changes display only, not numeric exactness.

## Distinguish invalid queries from execution failures

| Error | Meaning | Suggested handling |
| --- | --- | --- |
| `ProgrammingError` | Invalid La, schema/catalog/backend contract failure, incorrect parameters, or invalid lifecycle use | Fix the query, value types, database schema, or application logic. |
| `OperationalError` | Database opening/execution failure or failed data assertion | Report the failure; handle data validation and environment problems explicitly. |
| `NotSupportedError` | Requested backend is not included or an API/result feature is unsupported | Select an available backend/feature rather than silently changing semantics. |

For a reusable Python application boundary:

```python
import logging

# source contains the complete sale-by-id.la query; connection is still open.
try:
    row = connection.execute(source, {"sale_id": 10}).fetchone()
except la.ProgrammingError:
    logging.exception("Invalid sale query or parameters")
    raise
except la.OperationalError:
    logging.exception("Sale query execution failed")
    raise
```

The corresponding Node boundary can distinguish errors by class:

```javascript
import { ProgrammingError, OperationalError } from './bindings/node/index.mjs';

// source contains the complete sale-by-id.la query; connection is still open.
try {
  await connection.execute(source, { sale_id: 10n });
} catch (error) {
  if (error instanceof ProgrammingError) console.error('Invalid sale query or parameters');
  else if (error instanceof OperationalError) console.error('Sale query execution failed');
  throw error;
}
```

Neither boundary turns a query failure into an empty result or hides unexpected
exceptions. Do not log the parameter dictionary/object if it contains sensitive
values. Node error codes are `LA_PROGRAMMING`, `LA_OPERATIONAL`, and
`LA_NOT_SUPPORTED`. Catch rejected query promises with `try`/`catch`; `decimal()`
instead validates synchronously. See the full
[Python error contract](../reference/python.md#errors-and-execution-guarantees)
and [Node error contract](../reference/javascript.md#errors).

## Close connections reliably

Use Python's `with la.connect(...)` or Node's `try`/`finally` with
`await connection.close()`, as in the complete lookup recipes above. Python's
context closes resources; it does not implement `sqlite3`'s transaction context.
Node close rejects new submissions immediately and drains accepted work before
releasing the backend. Do not rely on garbage collection for prompt cleanup.

Python connections/cursors must stay in their creating thread. Node connections
cannot be transferred between worker threads; open a connection inside each
worker instead. The bindings expose no caller-managed transactions or DDL/DML.
