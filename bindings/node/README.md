# La for Node.js

Async JavaScript and TypeScript access to the Rust La query engine. Both SQLite
and DuckDB are included in the default native build. DuckDB is the default
engine; choose SQLite explicitly when needed.

## Local build

For the quick SQLite example, from the repository root with Node.js 22+,
Rust/Cargo, and a C toolchain:

```sh
npm --prefix bindings/node install
npm --prefix bindings/node run build:sqlite
node examples/javascript_bindings.mjs
```

This builds only SQLite and queries the existing `examples/v0.sqlite` prepared
by `examples/setup_example_dbs.py --sqlite-only`. It does not recreate the database.
Pass `{ backend: 'sqlite' }` explicitly with this build.

To include both engines, use `npm --prefix bindings/node run build` instead.
That build compiles DuckDB from source and can take several minutes. Use
`CARGO_BUILD_JOBS=2` to reduce parallel compiler memory use if necessary.
`build:dev` is the faster shared-library DuckDB alternative; it requires its
runtime libraries to be available, as in the repository development shell.

The package is currently local/private, not a published npm release. Build the
addon before importing it or installing this directory in another local project.
The resulting `la.node` is specific to its operating system and CPU architecture.

## Usage

```js
import { connect } from 'la-query';

const connection = await connect('examples/v0.sqlite', { backend: 'sqlite' });
try {
  const result = await connection.execute(`
    param sale_id: Int
    type Sale = { SALE_ID: Int, CUSTOMER_ID: Int, AMOUNT: Float }
    table<Sale>("SALES") |> filter(.SALE_ID == sale_id) |> limit(1)
  `, { sale_id: 10n });
  console.log(result.columns);
  const sale = result.rows[0]; // undefined when no sale matches
  console.log(sale); // { SALE_ID: 10n, CUSTOMER_ID: 1n, AMOUNT: 3.5 }
} finally {
  await connection.close();
}
```

CommonJS is also supported: `const { connect } = require('la-query')`.
TypeScript declarations are included. When running examples directly from this
checkout, they use relative imports instead of requiring npm installation.

The runnable JavaScript and TypeScript examples first list sales, then query one
sale by ID. They format the same output as the Python example:

```text
SALE_ID | CUSTOMER_ID | AMOUNT
9 | 2 | 31.00
10 | 1 | 3.50
11 | 5 | 12.00

Sale with ID 10: 10 | 1 | 3.50
```

The formatting changes display only; IDs remain BigInt and amounts remain
approximate Float/Number values. Float comparisons are not currently supported
by the SQLite adapter, so the examples filter by Int IDs instead. For the full
Python/Node instructions, see the repository's `docs/internal/binding-examples.md`.

Queries run off the JavaScript thread on a dedicated thread per connection.
Each `execute()` is independent and accepts exactly one result-producing La
expression plus declarations. Results are fully buffered, not streamed.

| La value | JavaScript value |
| --- | --- |
| Int | `bigint` (signed 64-bit range) |
| Float | `number` |
| Bool | `boolean` |
| String | `string` |
| NULL | `null` |
| Decimal parameter | `decimal('12.30')` |
| Decimal result | Exact `string`, identified by column metadata |

Ordinary strings bind as String, never Decimal. JavaScript numbers bind as Float,
never Int; pass `1n` for an Int parameter. Decimal support is DuckDB-only.
ADT/nested result values and explicit transaction/DDL/DML APIs are not supported.
BigInt results intentionally do not support plain `JSON.stringify()` without an
application-provided conversion.

`close()` rejects new submissions immediately, drains existing ones, then closes
the backend. Always await it in `finally`. Errors have familiar subclasses
(`ProgrammingError`, `OperationalError`, `NotSupportedError`) and `LA_*` codes.

## Tests

```sh
npm --prefix bindings/node test
npm --prefix bindings/node run test:types
```

Tests use Node's built-in SQLite API (Node 22.13+ recommended). When DuckDB is
built, its tests copy the existing `examples/v0.duckdb` into disposable test
directories; otherwise those tests are skipped. Tests do not recreate or replace
the sample databases.

See `docs/reference/javascript.md` and `docs/internal/javascript-bindings.md` in
the repository for the full API and development details.
