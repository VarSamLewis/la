# Set up the example databases

Run these commands from the repository root, with Python and the DuckDB CLI
available:

```sh
python examples/setup_example_dbs.py
```

This replaces two disposable sample files:

| File | Engine | Contents |
| --- | --- | --- |
| `examples/v0.duckdb` | DuckDB | Customers, sales with Decimal amounts, flattened invoices, and native STRUCT invoices. |
| `examples/v0.sqlite` | SQLite | The same customers, sales with approximate REAL amounts, and flattened invoices. No native STRUCT table. |

Each file has six customers, eleven sales, and six flattened invoices. DuckDB
also has six native invoices. These are the repository examples, not the separate
three-customer `tutorial.duckdb` dataset used in the
[database tutorial](../tutorial/prepare-sample-database.md).

The script was previously named `examples/setup_duckdb.py`; use
`examples/setup_example_dbs.py` for both engines now.

## Test SQLite

To create only the SQLite file, no DuckDB CLI or separate `sqlite3` executable is
needed; setup uses Python's standard-library SQLite driver:

```sh
python examples/setup_example_dbs.py --sqlite-only
la run sqlite examples/hello.la examples/v0.sqlite
```

The result is:

```text
┌───────┐
│ value │
├───────┤
│ 1     │
└───────┘
```

To inspect the generated SQL or start a session against the same file:

```sh
la compile sqlite examples/hello.la examples/v0.sqlite
la repl sqlite examples/v0.sqlite
```

The `sqlite` selector is positional, before the source/database paths. Filename
extensions do not choose an engine, and there is no automatic format detection.
Normal builds include both drivers; no extra build flags are required. If an
installed command does not recognize the selector, [reinstall it](../how-to/install-la.md#update-an-installed-command).

## Run the Python and Node examples

All three language-binding scripts read the existing `examples/v0.sqlite`:

```sh
python examples/python_bindings.py
node examples/javascript_bindings.mjs
node examples/typescript_bindings.ts
```

Build/install their bindings first using [run the binding examples](binding-examples.md).
That guide uses SQLite-only builds, avoiding the much slower bundled DuckDB C++
build. The TypeScript script requires Node 24 or Node 22.18+ with type stripping.
If the SQLite file already exists, there is no need to rerun database setup.

Each script lists sales with IDs at least 9, then fetches sale ID 10 through a
separate bound parameter. They print identical output while preserving native
Python tuple/int/float and Node object/bigint/number results internally. The
sample SQLite amounts are La `Float`, not exact Decimal. Int IDs are used for
filtering because Float comparisons are not currently adapted for SQLite.

## Test DuckDB

After running setup for both engines:

```sh
la run duckdb examples/hello.la examples/v0.duckdb
la compile duckdb examples/hello.la examples/v0.duckdb
la repl duckdb examples/v0.duckdb
```

The hello query returns the same `value = 1`. DuckDB remains the default, so
`la run examples/hello.la examples/v0.duckdb` is equivalent to explicit selection.

Use DuckDB for the full revenue example:

```sh
la run duckdb examples/v0.la examples/v0.duckdb
```

`v0.la` declares Decimal amounts and performs numeric aggregation. It is **not**
a SQLite example. SQLite's REAL sales column is deliberately approximate; La
will not treat it as exact Decimal. The SQLite adapter also rejects currently
unadapted arithmetic, division, `sum`, and `avg`. See the
[SQLite supported subset](sqlite-backend.md#supported-subset).

## Output paths and replacement safety

Defaults are resolved beside the setup script, even if it is invoked from another
working directory. To choose alternate output files:

```sh
python examples/setup_example_dbs.py path/to/sample.duckdb path/to/sample.sqlite
python examples/setup_example_dbs.py --sqlite-only path/to/sample.sqlite
```

Only use disposable, closed databases: setup replaces existing output files.
It builds each database in a temporary sibling directory and replaces that
output only after successful creation. A failed setup preserves that engine's
existing file. The two replacements are independent, not one atomic operation;
if SQLite setup fails after DuckDB succeeds, the DuckDB file has already changed.
Using the same output path for both engines is rejected.

From a checkout without an installed `la`, replace `la` with `cargo run --` in
the query commands. For environment setup and regression-test commands, see
[development](development.md).
