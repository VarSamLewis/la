# SQLite backend development

SQLite is selectable on the CLI and available as a library adapter.
DuckDB remains the default. This is a conservative implementation milestone,
not a claim of full DuckDB/SQLite equivalence.

## Build and try it

Normal builds include DuckDB and SQLite. With an installed `la`, select the
backend before positional paths:

```sh
la run sqlite query.la data.db
la compile sqlite query.la data.db
la repl sqlite data.db
```

For a ready-to-run checkout example:

```sh
python examples/setup_example_dbs.py --sqlite-only
la run sqlite examples/hello.la examples/v0.sqlite
```

The query returns `value = 1`. Without `--sqlite-only`, setup also creates
`examples/v0.duckdb` using the installed DuckDB CLI. Both sample files are
disposable and replaced by setup. SQLite shares the customer/sales/flattened
invoice fixtures but uses REAL for sales amounts and omits the native STRUCT
table. Existing Decimal-based examples such as `v0.la` are not SQLite examples.
See [example database setup](example-databases.md) for the expected smoke-test
output, matching DuckDB commands, custom output paths, and replacement safety.

`--db data.db` can replace the positional database argument. Omitting the backend
selects DuckDB, regardless of filenames or extensions; no auto-detection is used.
`--native-adts` is DuckDB-only. A command/session keeps one connection throughout
catalog checks, compilation, and execution. See the [CLI reference](../reference/cli.md).

For custom developer builds, `sqlite-backend` enables `rusqlite` with bundled
SQLite and scalar-function support. It needs a C toolchain but no system SQLite
installation or DuckDB library. From the repository root:

```sh
cargo run --no-default-features --features sqlite-backend --example sqlite-backend
cargo test --no-default-features --features sqlite-backend
```

The [Rust example](../../examples/sqlite_backend.rs) creates an in-memory database,
checks a La query, compiles through `Backend::compile_query`, binds an external
integer, and executes an assertion plus a filtered query. It returns only `Bea`.
Its explicit setup SQL is application code, not generated DDL or a new La write
feature. Existing file databases can be opened with `SqliteBackend::open(path)`;
`:memory:` remains alive for the lifetime of that backend instance.

Use `backend::sqlite::SqliteBackend` with the `Backend` trait. A generic
`repl::Session<SqliteBackend>` also works for library clients. `BackendKind::open`
and `repl::run_backend` provide dynamic driver selection through the common
interface. There is no `--backend` flag; the CLI selector is positional.

## Supported subset

- File and in-memory databases, with a persistent connection.
- Metadata checks through parameterized `pragma_table_xinfo`, including generated
  columns and views with compatible declared column types. Table/column matching
  is case-insensitive. The adapter does not evaluate views or scan rows to check
  the catalog.
- Scans, filters, projections, inner/left joins, grouping, `count`, `min`, `max`,
  `distinct`, `coalesce`, ordering with NULLs last in either direction, and limits.
- Int, Bool, String, finite Float literals/bindings, enums, and nullable variants
  where the selected expression's contracts are supported. Int-to-Float conversion
  uses `REAL`; this does not make Float arithmetic or comparisons portable.
- Named driver binding using the existing value-free placeholder manifest. Values
  are never interpolated. Parameterized execution diagnostics omit bound values.
- Matching portable flattened ADTs, with runtime checks for unknown tags, missing
  required payloads, and populated inactive payloads.
- Assertion preflights before downstream filtering, projection, or limits, run in
  a transaction sharing the result query's snapshot. False and NULL predicates
  fail; empty input passes. A failed check rolls back the adapter's transaction.
  Asserted execution rejects an already active caller transaction without rolling
  it back. Assertion messages retain quotes, Unicode, and embedded NUL characters.

The shared terminal table layout is the same as DuckDB's. SQLite values are shown
using their storage representation: Boolean results are `0`/`1`, not
`false`/`true`; NULL is `NULL`, and raw BLOB query results use hexadecimal notation.
`Backend::run` accepts raw SQL setup batches and queries, including WITH and
comments, but requires compiled-query bindings for SQL parameters. Raw SQL is an
explicit application escape hatch; it does not pass through La contract checks.
Like other raw SQL batch execution, it is not automatically atomic.

## Catalog trust and limits

SQLite type affinity is **not stored-data validation**. La trusts declared scalar
types and nullability, as it does with other adapters. The caller must ensure the
database actually contains compatible values: signed-64 integers, Boolean 0/1
values, appropriate text/real storage, and the declared NULL domain. Metadata
checks do not insert validation scans or silently certify dynamically typed data.

The initial catalog mapping accepts INTEGER affinity for Int, INTEGER affinity or
explicit BOOL/BOOLEAN declarations for Bool, REAL affinity for Float, and TEXT
affinity for String/enum tags. NUMERIC affinity is not accepted as exact Decimal
or as proof of an Int/Float representation. BLOB and untyped columns cannot
establish compatibility with a La scalar. Prefer explicitly typed source tables
or compatible views; native STRUCT storage is not supported.

The adapter rejects rather than changes these behaviors:

- Exact Decimal storage, literals, parameters, and arithmetic.
- Checked Int arithmetic and negation, because native SQLite may promote overflow
  to REAL. Integer SUM lacks La's checked signed-128 accumulator and signed-64 result.
- Division, Float arithmetic/comparisons, and non-finite Float literals/bindings
  whose selected contracts SQLite cannot preserve. In particular NaN must not
  silently become NULL.
- `sum` and `avg` pending contract-preserving accumulation and special-result
  handling, even where a particular finite dataset would work natively.
- Native composite constructor/field-access expressions. Flattened stored ADT
  matching works; this does not imply every ADT-valued expression is supported.

`SqliteDialect` can be used without the driver, but emitted error paths call
`la_error`. The adapter registers this scalar function on every connection;
standalone SQLite CLI connections cannot execute such SQL unchanged. This is
required for assertions and invalid-ADT errors, not a portable SQLite extension
automatically installed into database files.

## Tests and next work

`tests/sqlite_backend.rs` covers the library workflow, catalog failures and
metadata-only inspection, binding order/case/injection, NULLs, Unicode/NULs,
numeric rejection, joins/aggregates/ordering, flattened ADT errors, assertion
transactions, file persistence, and generic REPL sessions. With both drivers
enabled, it compares portable query results and assertion failures against DuckDB:

```sh
nix develop -c cargo test
```

`tests/backend_cli.rs` covers positional selectors, named/positional database paths,
misleading filename extensions, assertions, parameter binding, REPL recovery,
unsupported selectors, and builds missing an optional driver.

Numeric parity, richer composite expressions, and broader cross-engine
coverage follow separately; do not advertise native capability upgrades until
their lowering and tests preserve the [backend contracts](backend-contracts.md).
