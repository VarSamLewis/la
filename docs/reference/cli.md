# La CLI commands

This document describes the v0.0.1 `la` command-line interface. For supported
language features, see [feature status](../internal/status.md).

## Overview

| Command | Purpose | Backend required | Status |
| --- | --- | --- | --- |
| `la parse` | Validate a `.la` file | No | Implemented (v0) |
| `la compile` | Check against DuckDB catalog and emit SQL | Yes (DuckDB database for catalog checks) | Implemented (v0) |
| `la run` | Compile and execute against DuckDB | Yes (DuckDB CLI/database) | Implemented (v0) |
| `la repl [database.duckdb]` | Interactively compile and execute La submissions | Optional; defaults to `:memory:` | Implemented |

## Build profiles

La defaults to duckdb-rs's linked/downloaded DuckDB library, avoiding a compile
of DuckDB's C++ source tree. On NixOS, run development commands through
`nix develop` so the shared C++ runtime is available:

```bash
nix develop -c cargo run -- run examples/v0.la examples/v0.duckdb
nix develop -c cargo run -- --verbose run examples/v0.la examples/v0.duckdb
```

For a self-contained build that compiles DuckDB from source, explicitly enable
the `duckdb-bundled` feature:

```bash
cargo run --features duckdb-bundled -- run examples/v0.la examples/v0.duckdb
# or: cargo run-bundled run examples/v0.la examples/v0.duckdb
```

The `cargo run-bundled` alias is defined in `.cargo/config.toml`.

## Performance testing

Build once, then benchmark the binary directly (without Cargo's command
startup overhead). Run these from `nix develop`, which supplies the shared
library runtime required by the default linked DuckDB backend:

```bash
cargo build
target/debug/la run examples/v0.la examples/v0.duckdb

# Wall-clock benchmark with warmup and multiple runs.
hyperfine --warmup 3 \
  'target/debug/la run examples/v0.la examples/v0.duckdb'

# Linux hardware/software counters for one execution.
perf stat target/debug/la run examples/v0.la examples/v0.duckdb
```

For a single command from outside the shell:

```bash
nix develop -c target/debug/la run examples/v0.la examples/v0.duckdb
```

The bundled `examples/v0.duckdb` contains both the portable flattened and
native-`STRUCT` invoice tables. Run either representation against that same
database file:

```bash
nix develop -c cargo run -- run examples/payload_adt.la examples/v0.duckdb
nix develop -c cargo run -- run examples/payload_adt_native.la examples/v0.duckdb
```

To require the native layout (and fail instead of falling back if it is
unavailable), pass `--native-adts`:

```bash
nix develop -c cargo run -- run --native-adts examples/payload_adt_native.la examples/v0.duckdb
```

When the catalog contains a compatible native `STRUCT`, DuckDB uses it
automatically. `--native-adts` makes that representation mandatory and errors
if the requested native schema is absent or incompatible.

## `la repl`

```sh
la repl [database.duckdb]
```

Starts an interactive session using `rustyline` for line editing, arrow keys,
and history. Enter a La submission over one or more lines and terminate it with
a semicolon on its final line. Pressing Enter on earlier lines continues the
submission. The REPL strips the framing semicolon before parsing. EOF with an
unfinished submission reports an error; `Ctrl-C` cancels the current buffer.
Use `:quit` or `:q` to exit.

Each submission is a standalone La source unit, so declarations and `let`
bindings do not persist between submissions. The DuckDB connection does persist
for the session. It defaults to `:memory:` or uses the optional database path.
Query results and diagnostics are printed in the terminal. `:sql` displays the
most recently generated SQL, and `:help` lists interactive commands.

The check pipeline is:

1. **Formatting/style checks** - enforce strict formatting (spaces only, 4-space indents, no trailing whitespace, final newline).
2. **Syntax** - parse the `.la` source.
3. **Name/schema resolution** - resolve types, bindings, table sources, columns, aliases and lower to typed IR.
4. **Type/shape checks** - validate pipeline shapes and expression types.
5. **Catalog checks** - compare declared La schemas with the target DuckDB catalog (`compile`/`run`).
6. **SQL emit / execute** - generate SQL (`compile`) and optionally execute it (`run`).

Pass `--verbose` before or after the command to enable debug-level diagnostic
logs on stderr. For example, `la run --verbose examples/v0.la examples/v0.duckdb`
logs the parsed AST, lowered plans, and emitted SQL without changing normal
progress/result output.

`parse` is backend-independent and CI-friendly. `compile`/`run` are backend-aware.

## `la parse`

Validate a La source file.

```bash
la parse [--show] <file.la>
```

### What it does

- Reads the `.la` file.
- Runs backend-independent checks and prints step progress as it runs:
  - `[ok] Formatting checks`
  - `[ok] Syntax parsing`
  - `[ok] Name/schema resolution`
  - `[ok] Type/shape checks`
- Prints the final file status.
- Exits with code `0` when valid, `1` when invalid.

### Flags

- `--show` - print additional details. Currently prints the parsed AST. The status line is still printed after the details.

### Examples

```bash
# Validate only
cargo run -- parse examples/v0.la
# Parsing examples/v0.la
# [..] Formatting checks
# [ok] Formatting checks
# [..] Syntax parsing
# [ok] Syntax parsing
# [..] Name/schema resolution
# [ok] Name/schema resolution
# [..] Type/shape checks
# [ok] Type/shape checks
#
# examples/v0.la: valid La

# Validate and show AST
cargo run -- parse --show examples/v0.la
# ...steps...
# == AST ==
# ...AST...
# examples/v0.la: valid La
```

### Failure example

```bash
cargo run -- parse bad.la
# Parsing bad.la
# [..] Formatting checks
# [ok] Formatting checks
# [..] Syntax parsing
# [ok] Syntax parsing
# [..] Name/schema resolution
# [FAIL] Name/schema resolution
#       unknown binding `unknown_binding`
#
# bad.la: invalid La
# error: [name/schema resolution] unknown binding `unknown_binding`
```

## `la compile`

Check a La file, validate it against a DuckDB catalog, and emit DuckDB SQL.

```bash
la compile --db <db.duckdb> <file.la>
# or
la compile <file.la> <db.duckdb>
```

### What it does

- Runs the same backend-independent checks as `parse` (formatting, syntax, name/schema resolution, type/shape), printing step progress.
- Runs **Catalog checks** against the provided DuckDB database:
  - queries DuckDB `information_schema.columns`
  - verifies referenced tables exist
  - verifies declared columns exist
  - verifies declared La types are compatible with DuckDB column types
- Emits DuckDB SQL and prints it.
- Writes generated SQL to `target/<source-name>.sql`, creating `target/` when
  it does not already exist.

### Arguments/flags

- `--db <db.duckdb>` - DuckDB database path used for catalog/schema checks (required; can also be passed positionally).

### Example

```bash
cargo run -- compile --db examples/v0.duckdb examples/v0.la
```

```text
Compiling examples/v0.la
[..] Formatting checks
[ok] Formatting checks
[..] Syntax parsing
[ok] Syntax parsing
[..] Name/schema resolution
[ok] Name/schema resolution
[..] Type/shape checks
[ok] Type/shape checks
[..] Catalog checks
[ok] Catalog checks
[..] SQL emission
[ok] SQL emission

== SQL ==
SELECT
    c.CUSTOMER_ID,
    AVG(s.AMOUNT) AS AVG_AMOUNT
FROM CUSTOMER c
LEFT JOIN SALES s
    ON (c.CUSTOMER_ID = s.CUSTOMER_ID)
GROUP BY c.CUSTOMER_ID;
```

## `la run`

Compile a La file and execute it against DuckDB.

```bash
la run <file.la> [db.duckdb]
```

### What it does

- Runs backend-independent checks (formatting, syntax, name/schema resolution, type/shape), printing step progress.
- Runs **Catalog checks** against the target DuckDB database.
- Emits SQL.
- Executes the SQL against DuckDB.
- Prints the query result.
- Writes generated SQL to `target/<source-name>.sql`, creating `target/` when
  needed. Query results are printed only to the terminal.

If no database path is provided, `la run` defaults to `:memory:`. For the v0 example, an in-memory database will be empty unless the required tables are created first.

### Arguments

- `<file.la>` - La source file to compile and run.
- `[db.duckdb]` - optional DuckDB database path. Defaults to `:memory:`.

### Example

Create the sample database:

```bash
python3 examples/setup_duckdb.py examples/v0.duckdb
```

Run the query:

```bash
cargo run -- run examples/v0.la examples/v0.duckdb
```

Example output:

```text
Running examples/v0.la
[..] Formatting checks
[ok] Formatting checks
[..] Syntax parsing
[ok] Syntax parsing
[..] Name/schema resolution
[ok] Name/schema resolution
[..] Type/shape checks
[ok] Type/shape checks
[..] Catalog checks
[ok] Catalog checks
[..] SQL emission
[ok] SQL emission
[..] Execution
[ok] Execution

== Result ==
┌─────────────┬────────────┬────────────────────┬──────────────┐
│ CUSTOMER_ID │ SALE_COUNT │ AVG_AMOUNT         │ TOTAL_AMOUNT │
├─────────────┼────────────┼────────────────────┼──────────────┤
│ 1           │ 3          │ 11.166666666666666 │ 33.500       │
│ 2           │ 2          │ 18                 │ 36.000       │
│ 3           │ 2          │ 10                 │ 20.000       │
│ 4           │ 2          │ 30.125             │ 60.250       │
│ 5           │ 2          │ 55.995             │ 111.990      │
│ 6           │ 0          │ NULL               │ NULL         │
└─────────────┴────────────┴────────────────────┴──────────────┘
```

## Notes

- The `.la` file describes schema declarations and query logic; the DuckDB database provides the actual table data for `run`.
- `parse` should not require DuckDB or any backend service, making it suitable for CI.
- Catalog/schema compatibility checks against a real DuckDB database belong in `compile`/`run`, not `parse`.
- Multi-query files: when a file has multiple top-level query expressions, `compile`/`run` label outputs as `-- query N`.
