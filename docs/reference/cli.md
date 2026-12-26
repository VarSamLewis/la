# CLI reference

La checks source, emits SQL for DuckDB or SQLite, and optionally executes it. For interactive
usage and troubleshooting, see [Use the REPL](../how-to/use-the-repl.md).

## Commands

`--verbose` enables diagnostic logs on stderr and can appear before or after the
command. `la --help`, `la <command> --help`, and `la --version` need no source file
or database. A bare `la file.la` is shorthand for `la parse file.la`.
Use `la --help` for the command list and `la <command> --help` (or `-h`) for
that command's purpose, arguments, and applicable options. For example,
`la test --help` explains recursive discovery and `la run --help` lists database
and parameter options. Help does not read source files or open a database.

| Command | Purpose | Database |
| --- | --- | --- |
| `la parse [--show] <file.la>` | Parse, resolve names, and check types/shapes; `--show` prints the AST | Not used |
| `la fmt [--check] <file.la>` | Format in place; `--check` checks without writing | Not used |
| `la test <path>` | Evaluate scalar example tests in a file or recursively discovered directory | Not used |
| `la compile [duckdb\|sqlite] [--native-adts] <file.la> <db>` | Check the catalog/contracts and emit SQL | Required |
| `la run [duckdb\|sqlite] [--native-adts] [--param name=value] <file.la> [db]` | Compile and execute | Defaults to `:memory:` |
| `la repl [duckdb\|sqlite] [--native-adts] [db]` | Start a stateful interactive session | Defaults to `:memory:` |

`--native-adts` requires compatible native DuckDB STRUCT storage for payload
ADTs and is rejected with SQLite. Without the flag, compatible native DuckDB layouts may be selected automatically;
otherwise flattened columns are used. See [native ADT setup](../how-to/use-native-adts.md).
`parse`, `fmt`, and `test` reject database and native-layout flags.

## Database arguments

Put the backend name before positional paths on `compile`, `run`, and `repl`:

```sh
la compile sqlite query.la data.db
la run sqlite query.la data.db
la repl sqlite data.db
la run duckdb query.la data.db
```

Normal builds include both drivers. Omitting the selector preserves the DuckDB
default; file names, extensions, and file contents do not select an engine.
PostgreSQL, Snowflake, and other remote adapters are not implemented. SQLite has
a [conservative supported subset](../internal/sqlite-backend.md), including
explicit numeric rejections rather than silent changes to La semantics.

Existing commands remain supported without warnings:

```sh
la compile query.la data.duckdb
la run query.la data.duckdb
la repl data.duckdb
```

After the optional selector, `compile`/`run` take the source file then the
database; `repl` takes only the database. Options may appear around these
arguments, and `--db <path>` can replace the positional database path:

```sh
la run sqlite --db data.db --param minimum=2 query.la
```

The backend must be the first positional token. A source/database file literally
named `sqlite` or `duckdb` in that position can be passed as `./sqlite` or
`./duckdb` to avoid interpreting it as a selector. Specify the database once:
repeating `--db` or mixing named and
positional database arguments is an argument error. A missing `--db` value is
also an error. `compile` requires a database argument in either form.

`:memory:` selects a fresh, empty database for the command/session. La does not
create tables or run DDL from source, so ordinary queries over declared tables
need an already initialized database file. Create it externally with the chosen engine,
then pass its path; see [prepare the tutorial database](../tutorial/prepare-sample-database.md).
An embedding application may initialize its own connection before using the
compiler/backend APIs, but the CLI does not provide an initialization hook.

## Parameter values

Declare external values in source with `param name: Type`. Repeat `--param`
when executing to supply multiple values:

```sh
la run --db examples/v0.duckdb --param minimum_amount=100.00 examples/parameterized-query.la
```

`--param` is supported only by `run`. `parse` checks declarations without values;
`compile` also generates SQL without values. Names are case-sensitive. All
parameters used by any query must be supplied before execution begins; unused
declarations may be omitted. Unknown names, duplicates, wrong types, NULL for non-nullable types,
and out-of-range values are errors. Values are bound through the selected driver's prepared
statement API, never interpolated into SQL.

| Declared type | Value syntax | Shell example |
| --- | --- | --- |
| `Int` | Signed base-10 integer | `--param count=-10` |
| `Decimal` | Signed fixed-point digits; no exponent notation | `--param amount=100.00` |
| `Float` | Binary64 number, optional `f` suffix, or `NaN`/`inf`/`-inf` | `--param ratio=1.25f` |
| `Bool` | `true` or `false` | `--param enabled=true` |
| `String` | Double-quoted La string with its usual escapes | `--param 'name="O\u{27}Brien"'` |
| Any nullable type | Unquoted `null` | `--param name=null` |

SQLite rejects Decimal parameters and non-finite Float bindings. SQLite Boolean
results display as storage integers `0`/`1`; DuckDB displays `false`/`true`.

The declared type determines how each value is parsed. For the example's
`param minimum_amount: Decimal`, these supply the same exact threshold:

```sh
la run --db examples/v0.duckdb --param minimum_amount=10 examples/parameterized-query.la
la run --db examples/v0.duckdb --param minimum_amount=10.00 examples/parameterized-query.la
```

The first command binds a Decimal, not an Int that DuckDB must reinterpret.
An amount displayed as `10.000` reflects the result column's Decimal scale;
it does not mean the threshold had to be written with three fractional digits.
See [binding types and numeric promotion](types.md#binding-types-and-numeric-promotion)
for the distinction between parameter parsing and numeric expression promotion.

Shell quoting and La string quoting are separate: `--param 'name="null"'`
binds the text `null`, while `--param name=null` binds SQL NULL. Decimal
precision/scale rules are documented under [parameter types](types.md#parameter-types).
Float input also accepts exponent notation; this does not extend source-literal syntax.

Generated SQL and manifests contain no supplied values, and binding diagnostics
omit values. Queries can intentionally return their parameter values in results.
Command-line arguments may be visible in shell history and process listings;
do not treat `--param` as a secret-storage mechanism.

## Example tests

```sh
la test examples/example-tests.la
la test .
```

`test` accepts one explicit source file or directory. For a directory, it
recursively discovers regular `.la` files in sorted path order. Hidden entries,
`target` and `node_modules` directory entries, and symlink entries are ignored;
symlinks are not followed during discovery. Other ignore rules, including
`.gitignore`, are not interpreted. Explicit file paths retain the existing behavior.

Files are parsed to discover real test declarations, not matching text in
comments or strings. Valid files without tests are skipped without semantic
checking or execution. Unreadable or malformed discovered source files report
errors, not silent skips. Each file is an independent scope; declarations are
not imported from neighboring files. Discovery adds no filesystem access to La
test expressions.

All tests in the requested file or directory run. Test bodies in each test-bearing
file are checked before that file's tests execute. A source with tests does not
require a query expression. See the
[test syntax and supported subset](syntax.md#example-tests).
There are no test-specific selection flags. To limit a run, pass a file or a
smaller directory; shared `--help`/`-h` and `--verbose` remain available.

Tests run in source order using the La evaluator, without SQL generation, SQL
artifacts, or a database connection. Top-level queries in the same source are
checked but not executed. Failed expectations and evaluation errors stop that
test, not subsequent tests. Output distinguishes PASS, FAIL, and ERROR and
includes one combined summary; failures include the statement location and
observed values.
Directory discovery qualifies test names with their source paths and preserves
source order within each file. A failing or invalid file does not prevent later
files from running. File/discovery errors contribute to the error count.

No tests found is an error, not a successful empty run. Exit 0 means every test
passed; exit 1 covers failed expectations, evaluation errors, no tests, and invalid
source. Invalid CLI arguments exit 2. `--db`,
`--param`, `--native-adts`, `--show`, and `--check` are not supported by `test`.
Property generation and relation fixtures are not implemented.

`parse`, `compile`, and `run` do not execute test blocks. Static checking does
not prove that expectations pass. See [Write example tests](../how-to/write-example-tests.md).

## Formatting

`la fmt file.la` formats in place. `la fmt --check file.la` leaves the file
unchanged and exits 1 if formatting would change it, or if syntax is invalid;
already formatted files exit 0. Invalid syntax is never written back. Formatting
does not require semantic validity or a database. Ordinary checking/compilation
accepts valid syntax regardless of style; see [formatting policy](syntax.md#formatting).

## Validation and outputs

Applicable stages run in this order:

1. Syntax parsing.
2. Name/schema resolution and type/pipeline-shape checking.
3. Selected-backend catalog compatibility (`compile`/`run`).
4. Backend semantic-contract checks (`compile`/`run`).
5. SQL emission (`compile`/`run`).
6. Validation of supplied parameter names, types, ranges, and required values (`run`).
7. SQL execution with driver-bound values (`run`).

Catalog and backend-contract checks inspect metadata, not all stored values.
Unsupported semantics are rejected with a reason before emission/execution.
See [types](types.md) for numeric and input-contract guarantees.

Queries containing `assert` compile into transactional SQL scripts: standalone
assertion checks precede the result SELECT. `compile` emits these checks without
executing them. `run` and consuming REPL queries execute them in one snapshot,
returning only the final query result and rolling back on failure. An assertion
failure exits 1 for `run` or returns an error to the REPL prompt. The transaction
boundary is one asserted query, not the entire source file. Parameters used
only by a check are still required and appear in the query's parameter manifest.
See [Validate query data](../how-to/validate-query-data.md).
SQLite error paths use an adapter-registered `la_error` function; generated
assertion/ADT SQL cannot be run unchanged in an ordinary SQLite CLI connection.

`compile` prints SQL. `run` prints check progress and query results. Both write
`target/<source-stem>.sql` relative to the working directory, creating `target/`
if needed. Sources with the same file stem share that artifact name. The REPL
prints results but does not write SQL artifacts.

`run` displays result tables only after all queries in the file succeed. On an
execution failure, it prints the message once, with source-file and query-number
context where applicable. The intentionally failing second query in
[`examples/assertions.la`](../../examples/assertions.la) demonstrates this:

```text
[FAIL] Execution
examples/assertions.la: error: [exec] query 2: assertion failed: Intentional failure: every sale must be below 10
```

`compile` and successful binding validation in `run` also write
`target/<source-stem>.params.tsv`, a value-free manifest with `query`,
`placeholder`, `name`, and `type` columns. Query numbers are one-based;
each query lists only its referenced parameters, sorted by La name. Repeated
references reuse a named placeholder. Placeholder names may be encoded to
preserve case-sensitive La names in DuckDB; use the manifest rather than
guessing them. Parameter-free files produce a header-only manifest.

| Exit code | Meaning |
| --- | --- |
| 0 | Success (including REPL EOF) |
| 1 | File, syntax, semantic, catalog, execution, test, or format-check failure |
| 2 | Invalid command-line arguments |

REPL submission errors return to the prompt. Accepted declarations persist only
after a whole submission succeeds; this is not a database transaction and does
not undo earlier database effects. See the [REPL guide](../how-to/use-the-repl.md#state-and-errors).

## Examples

```sh
la parse query.la
la fmt --check query.la
la test examples/example-tests.la
la compile --db data.duckdb query.la
la run --db data.duckdb query.la
la repl --db data.duckdb
la run sqlite query.la data.db
la compile sqlite query.la data.db
la repl sqlite data.db
```

These commands use an installed `la` executable; see [installation](../how-to/install-la.md).
For ready-to-run checkout fixtures, see [example database setup](../internal/example-databases.md).
Once those files are prepared, the same source can exercise both engines:

```sh
la run sqlite examples/hello.la examples/v0.sqlite
la run duckdb examples/hello.la examples/v0.duckdb
```

Both return `value = 1`; the Decimal-based `examples/v0.la` remains DuckDB-only.
From a source checkout, prefix arguments with `cargo run --` instead; build
profiles and development-shell instructions belong in the
[development guide](../internal/development.md).
