# CLI reference

La checks source, emits DuckDB SQL, and optionally executes it. For interactive
usage and troubleshooting, see [Use the REPL](../how-to/use-the-repl.md).

## Commands

`--verbose` enables diagnostic logs on stderr and can appear before or after the
command. `la --help`, `la <command> --help`, and `la --version` need no source file
or database. A bare `la file.la` is shorthand for `la parse file.la`.

| Command | Purpose | Database |
| --- | --- | --- |
| `la parse [--show] <file.la>` | Parse, resolve names, and check types/shapes; `--show` prints the AST | Not used |
| `la fmt [--check] <file.la>` | Format in place; `--check` checks without writing | Not used |
| `la compile [--native-adts] --db <db> <file.la>` | Check the catalog/contracts and emit SQL | Required |
| `la run [--native-adts] [--db <db>] <file.la>` | Compile and execute | Defaults to `:memory:` |
| `la repl [--native-adts] [--db <db>]` | Start a stateful interactive session | Defaults to `:memory:` |

`--native-adts` requires compatible native DuckDB STRUCT storage for payload
ADTs. Without the flag, compatible native layouts may be selected automatically;
otherwise flattened columns are used. See [native ADT setup](../how-to/use-native-adts.md).
`parse` and `fmt` reject database and native-layout flags.

## Database arguments

Prefer `--db <path>` consistently for `compile`, `run`, and `repl`. Positional
database arguments remain supported without warnings:

```sh
la compile query.la data.duckdb
la run query.la data.duckdb
la repl data.duckdb
```

For `compile`/`run`, the first positional argument is always the La source file;
the second is the database. For `repl`, the only positional argument is the
database. Specify the database once: repeating `--db` or mixing named and
positional database arguments is an argument error. A missing `--db` value is
also an error. `compile` requires a database argument in either form.

`:memory:` selects a fresh, empty database for the command/session. La does not
create tables or run DDL from source, so ordinary queries over declared tables
need an already initialized database file. Create it externally with DuckDB,
then pass its path; see [prepare the tutorial database](../tutorial/prepare-sample-database.md).
An embedding application may initialize its own connection before using the
compiler/backend APIs, but the CLI does not provide an initialization hook.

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
3. DuckDB catalog compatibility (`compile`/`run`).
4. Backend semantic-contract checks (`compile`/`run`).
5. SQL emission (`compile`/`run`).
6. SQL execution (`run`).

Catalog and backend-contract checks inspect metadata, not all stored values.
Unsupported semantics are rejected with a reason before emission/execution.
See [types](types.md) for numeric and input-contract guarantees.

`compile` prints SQL. `run` prints its generated SQL and query results. Both write
`target/<source-stem>.sql` relative to the working directory, creating `target/`
if needed. Sources with the same file stem share that artifact name. The REPL
prints results but does not write SQL artifacts.

| Exit code | Meaning |
| --- | --- |
| 0 | Success (including REPL EOF) |
| 1 | File, syntax, semantic, catalog, execution, or format-check failure |
| 2 | Invalid command-line arguments |

REPL submission errors return to the prompt. Accepted declarations persist only
after a whole submission succeeds; this is not a database transaction and does
not undo earlier database effects. See the [REPL guide](../how-to/use-the-repl.md#state-and-errors).

## Examples

```sh
la parse query.la
la fmt --check query.la
la compile --db data.duckdb query.la
la run --db data.duckdb query.la
la repl --db data.duckdb
```

These commands use an installed `la` executable; see [installation](../how-to/install-la.md).
From a source checkout, prefix arguments with `cargo run --` instead; build
profiles and development-shell instructions belong in the
[development guide](../internal/development.md).
