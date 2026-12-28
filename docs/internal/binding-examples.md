# Run the binding examples

The Python, JavaScript, and TypeScript examples all read the same existing
`examples/v0.sqlite` database, print the same sales table, and query one sale by
a bound ID. They do not create tables, insert rows, or recreate the database.
Run the commands below from the repository root.

For a guided lesson after setup, follow [query sales from Python](../tutorial/query-from-python.md)
or [query sales from JavaScript/TypeScript](../tutorial/query-from-node.md). For
individual tasks, see [parameter binding](../how-to/bind-query-parameters.md) and
[results and errors](../how-to/handle-binding-results.md).

## Prepare the sample database only if needed

If `examples/v0.sqlite` already exists from the example setup, reuse it. Otherwise:

```sh
python examples/setup_example_dbs.py --sqlite-only
```

**Setup replaces the disposable SQLite sample file if it already exists.** Do not
run it against a database containing work you want to preserve. This SQLite-only
setup uses Python's standard library; it does not need DuckDB or a SQLite CLI.
See [example databases](example-databases.md) for custom paths and replacement safety.

The scripts look up the database beside their own source files, not relative to
the shell's current directory. A missing file produces an error instead of
silently creating a new, empty database.

## Python

Python 3.10+, Rust/Cargo, and a C toolchain are required for the local build:

```sh
python3 -m venv bindings/python/.venv
source bindings/python/.venv/bin/activate
python -m pip install ./bindings/python
python examples/python_bindings.py
```

The default Python extension bundles only SQLite. There is no DuckDB C++ source
build in this workflow. The distribution name is `la-query`; import it as `la`.
For editable development, tests, and optional DuckDB builds, see
[Python binding development](python-bindings.md).

## JavaScript and TypeScript

Use Node.js 22+, npm, Rust/Cargo, and a C toolchain. To run the TypeScript file
directly without a transpiler, use Node 24 or Node 22.18+ with native type stripping.

```sh
npm --prefix bindings/node install
npm --prefix bindings/node run build:sqlite
node examples/javascript_bindings.mjs
node examples/typescript_bindings.ts
```

`build:sqlite` builds **only SQLite**, not DuckDB, and writes `bindings/node/la.node`.
It works for both JavaScript and TypeScript; there is no separate TypeScript
engine. Both scripts explicitly select `backend: 'sqlite'` because the Node API's
default engine remains DuckDB. The source-checkout examples use relative imports;
they do not require a published npm package.

Do not substitute plain `npm --prefix bindings/node run build` for this quick
workflow: that command bundles both engines and compiles DuckDB's C++ sources,
which can take many minutes. `build:dev` is another, shared-library DuckDB build,
not the SQLite-only option. Each build replaces the same addon file; inspect
`availableBackends` to see what the current addon contains. See
[JavaScript binding development](javascript-bindings.md) for the full build choices.

## Matching output and single-row lookup

All three scripts produce exactly:

```text
SALE_ID | CUSTOMER_ID | AMOUNT
9 | 2 | 31.00
10 | 1 | 3.50
11 | 5 | 12.00

Sale with ID 10: 10 | 1 | 3.50
```

The first query binds a minimum sale ID of `9` (`9n` in JavaScript/TypeScript).
The second binds sale ID `10` (`10n`) to an equality filter and limits the result
to one row. Python reads it with `fetchone()`; Node reads `result.rows[0]`. A
missing ID is displayed as `not found`. Every execution declares its own schema.

Matching display does not mean identical native row types: Python returns tuples
with `int`/`float`; Node returns objects with `bigint`/`number`. BigInt IDs are
formatted directly as text, without narrowing them to Number. Amounts are shown
with two decimal places for display only. The SQLite sample stores approximate
REAL amounts, so all three scripts declare them as La `Float`, not `Decimal`.
They filter on Int IDs because the SQLite adapter conservatively rejects Float
comparisons it cannot implement with La's full numeric semantics.

## Shared engine, different language APIs

Both bindings call the same Rust execution layer in `src/execution.rs`: parsing,
type checking, SQL compilation, catalog/contract checks, parameter validation,
assertions, and typed backend results are shared. JavaScript and TypeScript use
one Node library; TypeScript adds declarations, not a second engine.

| Behavior | Python | JavaScript/TypeScript |
| --- | --- | --- |
| Bridge | PyO3 | napi-rs |
| Execution | Synchronous, currently holds the GIL | Async, dedicated Rust thread per connection |
| Fetching | Cursor fetch methods | Buffered `result.rows` array |
| Row values | Tuples | Objects keyed by column name |
| Int | `int` | `bigint` |
| Float | `float` | `number` |
| DuckDB Decimal | `decimal.Decimal` | Exact result strings; `decimal()` for parameters |

Both APIs fully buffer results and require each execution to include its own
declarations. Neither exposes DDL/DML or caller-managed transactions. Their
terminal examples deliberately share a display format without changing these
language-specific APIs or relaxing numeric contracts.

## A build waits for a file lock

`Blocking waiting for file lock on build directory` means another Cargo process
is using the same build directory. This can be another binding build, `cargo
test`, or a previously started DuckDB source build. It is not an npm dependency
installation error.

Let the active build finish, or deliberately cancel that build in its terminal
before starting the SQLite-only command. Merely cancelling a waiting process
does not stop the build holding the lock. Do not delete Cargo lock files or the
`target/` directory to force concurrent builds.
