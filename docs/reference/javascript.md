# JavaScript and TypeScript API

The `la-query` Node.js package exposes asynchronous La queries through a native
napi-rs addon over the existing Rust compiler and execution layer. It supports
CommonJS and ESM, with TypeScript declarations. This is a Node.js library, not a
browser/WASM implementation.

Start with the [JavaScript/TypeScript tutorial](../tutorial/query-from-node.md)
for a step-by-step lesson. For task-focused recipes, see
[bind application values](../how-to/bind-query-parameters.md) and
[fetch results and handle errors](../how-to/handle-binding-results.md).

## Query an existing database

The JavaScript and TypeScript examples query the existing SQLite `SALES` table,
then fetch a single sale by ID. Runnable files are
[`javascript_bindings.mjs`](../../examples/javascript_bindings.mjs) and
[`typescript_bindings.ts`](../../examples/typescript_bindings.ts). For installation
and database preparation, see [run the binding examples](../internal/binding-examples.md).

```javascript
import { connect } from 'la-query';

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

  const lookup = await connection.execute(lookupQuery, { sale_id: 10n });
  const row = lookup.rows[0];
  console.log();
  console.log('Sale with ID 10:', row ? formatRow(row) : 'not found');
} finally {
  await connection.close();
}
```

Output with the sample data, identical to the Python example:

```text
SALE_ID | CUSTOMER_ID | AMOUNT
9 | 2 | 31.00
10 | 1 | 3.50
11 | 5 | 12.00

Sale with ID 10: 10 | 1 | 3.50
```

La Int parameters use BigInt (`9n`, `10n`), never JavaScript Number. The lookup
binds its ID separately from the source, returns at most one row, and yields
`undefined` at `lookup.rows[0]` when nothing matches. Each execution includes
its schema because declarations do not persist between calls.

The sample's REAL amounts use La `Float` and JavaScript `number`. Two-decimal
formatting only changes presentation; it does not turn approximate storage into
exact Decimal. Filtering uses Int IDs rather than unsupported SQLite Float
comparisons. Native results remain object rows with BigInt IDs.

For CommonJS, use `const { connect } = require('la-query')`. The TypeScript API
has the same methods and value rules as JavaScript; it does not infer a static
row shape from a La source string. Row fields have the `Value` union type.

La queries existing tables. Database creation, data loading, and migrations
remain external to this package.

## API

- `connect(database = ':memory:', { backend = 'duckdb' } = {})` returns
  `Promise<Connection>`. Paths are strings. Backend names are `duckdb` and
  `sqlite`, never inferred from filenames. The default build includes both
  engines. The default engine is DuckDB, unlike the Python package's SQLite
  default. An in-memory connection starts empty; the API cannot wrap an existing
  JavaScript database driver's connection.
- `availableBackends` is a frozen array of enabled backend names.
- `connection.execute(source, parameters = {})` returns
  `Promise<{ columns: Column[], rows: Row[] }>`.
- `connection.close()` returns `Promise<void>` and is idempotent. New submissions
  fail as soon as closing begins. Previously submitted queries finish before
  the backend is released; their buffered results remain usable.
- `decimal(text)` marks a fixed-point string as an exact Decimal parameter.
  It rejects numbers, scientific notation, and non-finite strings. Precision
  and scale are checked against the La declaration during execution.

The repository's binding examples use an existing SQLite sample database and
a quick SQLite-only addon build. With that build, pass `{ backend: 'sqlite' }`
explicitly; the API's default backend remains DuckDB, and requesting an engine
not included in the addon raises `NotSupportedError`.

An execution accepts declarations and exactly one result-producing expression.
No declarations or parameter values persist between executions. Multiple
expressions, declaration-only submissions, and SQL text are not supported.
Parameter objects contain named values keyed by La parameter names, without
SQL placeholder prefixes. Unknown names, missing required parameters, unsupported
values, and type/range mismatches fail before execution. Parameters declared but
unused may be omitted. SQL and parameter values remain separate.

## Results and exact values

Rows are ordinary objects with own properties for each column name, including
names such as `__proto__`. No array/cursor/row-factory mode is exposed initially.
Column metadata is available even when a query returns zero rows:

```javascript
{
  columns: [
    { name: 'SALE_ID', type: 'Int', nullable: false },
    { name: 'CUSTOMER_ID', type: 'Int', nullable: false },
    { name: 'AMOUNT', type: 'Float', nullable: false }
  ],
  rows: [{ SALE_ID: 9n, CUSTOMER_ID: 2n, AMOUNT: 31 }]
}
```

The `type` field contains the La type name, or the declared enum name;
`nullable` separately records La nullability.

| La type | JavaScript parameter | JavaScript result |
| --- | --- | --- |
| Int | `bigint`, checked as signed 64-bit | `bigint` |
| Float | `number` | `number` |
| Bool | `boolean` | `boolean` |
| String | `string` | `string` |
| Decimal | `decimal('12.30')` | Exact decimal `string` |
| Nullable value | `null` | `null` |
| Enum | Not supported as an external parameter | Constructor name as `string` |

There is no implicit Int/Float coercion: use `1n`, not `1`, for a La Int.
Strings remain String parameters unless explicitly marked with `decimal()`.
Decimal results must not be passed through `Number()` if exactness is required.
Scale may be reflected by trailing zeroes in the returned string. SQLite cannot
provide exact Decimal support; its existing backend restrictions still apply.
See [types and schemas](types.md).

ADT and arbitrary nested/temporal/blob results are not supported. Project
supported scalar fields instead. Invalid scalar storage representations are
rejected rather than silently coerced. Plain `JSON.stringify()` cannot serialize
BigInt values; callers must explicitly choose their JSON representation.

## Concurrency and resource ownership

Each connection creates, uses, and drops its Rust backend on a dedicated thread.
Parsing, compilation, catalog checks, assertion preflights, and database execution
run off the JavaScript event loop. Calls on one connection are serialized in
submission order, including calls made without awaiting previous results.
Separate connections can execute independently. Promise callbacks still follow
normal JavaScript scheduling.

Backend file-locking rules still apply. Connections currently open databases in
the backend's normal read/write mode, so separate processes cannot simultaneously
open the same DuckDB file this way, even if their La queries are read-only.

Results are buffered during execution, then converted to JavaScript objects on
the JavaScript thread. Large result conversion can therefore still pause the
event loop; this version is not a streaming API. Native async tasks use Node's
worker pool to wait for connection replies, so high concurrency can contend
with other work using that pool. There is no queue limit or cancellation API.

Always explicitly await `close()` in `finally`. Garbage collection eventually
drops an unused handle and lets its owning thread release the backend, but GC
is not a deterministic cleanup mechanism. Connections cannot be transferred
between Node worker threads; open a separate connection inside each worker.

There is no explicit transaction, async cursor, DDL/DML, or persistent declaration
session API. Data assertion preflights and their result query still run in one
backend-managed transaction/snapshot. Failure exposes no rows and leaves the
connection usable.

## Errors

`LaError` extends JavaScript `Error`. `DatabaseError` extends `LaError`, with:

| Class | Code | Typical causes |
| --- | --- | --- |
| `ProgrammingError` | `LA_PROGRAMMING` | Invalid La, schema/catalog/backend contract failures, parameter or lifecycle errors |
| `OperationalError` | `LA_OPERATIONAL` | Opening/execution failures, failed assertions, unexpected worker exit |
| `NotSupportedError` | `LA_NOT_SUPPORTED` | Unknown or unavailable backend, unsupported result types |

Native diagnostic text is preserved, and native errors are retained as `cause`.
Binding errors and parameterized execution errors omit supplied values.
`execute()` and `connect()` reject promises for errors; `decimal()` validates
synchronously and throws `ProgrammingError` for invalid inputs.

For local native-addon builds, tests, and packaging boundaries, see
[JavaScript binding development](../internal/javascript-bindings.md).
