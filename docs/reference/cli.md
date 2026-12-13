# CLI reference

The `la` command-line tool parses La source, compiles it to DuckDB SQL, and can
execute the resulting query. The current backend is DuckDB.

## Commands at a glance

| Command | Purpose | Database needed |
| --- | --- | --- |
| `la parse <file.la>` | Parse and validate source without a database | No |
| `la compile <file.la> <db>` | Validate against catalog and emit SQL | Yes |
| `la run <file.la> [db]` | Validate, compile, and execute | Optional; defaults to `:memory:` |

Run `la --help` or `la <command> --help` for options supported by the installed
binary. A bare `la file.la` is shorthand for `la parse file.la`.

## `la parse`

```sh
la parse [--show] <file.la>
```

Runs formatting, parsing, name/schema resolution, and type/shape checks. It does
not open a database or verify that a declared table exists. `--show` includes
additional parsed representation details. A valid file exits successfully;
validation errors are printed with the failing stage and a nonzero exit status.

## `la compile`

```sh
la compile [--db <database>] <file.la> [database]
```

Checks the source, consults the DuckDB catalog for referenced tables and
declared column/type compatibility, then emits SQL. The SQL is printed and
written to `target/<source-name>.sql` (creating `target/` if needed). A database
path can be supplied with `--db` or positionally as supported by the CLI.

Compilation is query compilation, not schema migration: it does not create
tables or install `CHECK` constraints.

## `la run`

```sh
la run [--native-adts] [--verbose] <file.la> [database]
```

Performs the same checks as compile, emits SQL, executes it against DuckDB, and
prints results. If no database is specified, it uses `:memory:`; that database
is empty unless the program or caller initializes it. Generated SQL is also
written under `target/`.

`--native-adts` requires compatible native DuckDB `STRUCT` storage for payload
ADTs; without it, compatible native structures may be selected automatically,
otherwise flattened storage is used. `--verbose` enables diagnostic logging on
stderr, including compiler representations and SQL.

## Validation stages

The tool reports progress through applicable stages:

1. Formatting checks.
2. Syntax parsing.
3. Name and schema resolution.
4. Type and pipeline-shape checks.
5. DuckDB catalog checks (`compile` and `run`).
6. SQL emission.
7. SQL execution (`run` only).

`parse` is backend-independent. `compile` and `run` currently require DuckDB.

## Examples

```sh
la parse examples/v0.la
la compile --db examples/v0.duckdb examples/v0.la
la run examples/v0.la examples/v0.duckdb
la run --native-adts examples/payload_adt_native.la examples/v0.duckdb
```

For runnable samples and database preparation, see the repository's
[`examples/`](../../examples/) and [tutorials](../tutorial/hello-world.md).

## Outputs and failures

Successful `compile` prints generated SQL; successful `run` prints result rows.
Both write the generated SQL file beneath `target/`. Validation failures
identify the stage when available; DuckDB execution failures are reported by
the backend. Paths and default database behavior are relative to the current
working directory unless an absolute path is supplied.
