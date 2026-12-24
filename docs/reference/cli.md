# CLI reference

The `la` command-line tool parses La source, compiles it to DuckDB SQL, and can
execute the resulting query. The current backend is DuckDB.

## Commands at a glance

| Command | Purpose | Database needed |
| --- | --- | --- |
| `la parse <file.la>` | Parse and validate source without a database | No |
| `la fmt [--check] <file.la>` | Format source, or check style without writing | No |
| `la compile <file.la> <db>` | Validate against catalog and emit SQL | Yes |
| `la run <file.la> [db]` | Validate, compile, and execute | Optional; defaults to `:memory:` |
| `la repl [--db <db>]` | Start a stateful interactive query session | Optional; defaults to `:memory:` |

Run `la --help` or `la <command> --help` for options supported by the installed
binary. A bare `la file.la` is shorthand for `la parse file.la`.

## `la parse`

```sh
la parse [--show] <file.la>
```

Runs parsing, name/schema resolution, and type/shape checks. It does
not open a database or verify that a declared table exists. `--show` includes
additional parsed representation details. A valid file exits successfully;
validation errors are printed with the failing stage and a nonzero exit status.
Formatting style does not affect source validity; use `la fmt --check` separately.

## `la fmt`

```sh
la fmt <file.la>
la fmt --check <file.la>
```

Formats a UTF-8 source file in place. `--check` leaves it unchanged and exits 1
if formatting would change it (or if syntax is invalid); already formatted files
exit 0. Invalid syntax is never written back. No database or semantic validation
is needed, and aliases remain accepted during ordinary compilation.
See [source formatting](syntax.md#formatting) for the exact formatting policy.

## `la compile`

```sh
la compile [--db <database>] <file.la> [database]
```

Checks the source, consults the DuckDB catalog for referenced tables and
declared column/type compatibility, checks backend semantic contracts, then
emits SQL. The SQL is printed and
written to `target/<source-name>.sql` (creating `target/` if needed). A database
path can be supplied with `--db` or positionally as supported by the CLI.

Compilation is query compilation, not schema migration: it does not create
tables or install `CHECK` constraints.

Backend-contract checks inspect numeric type metadata, not table rows. They
reject unsupported exact Decimal ranges or incompatible arithmetic semantics
before SQL emission. Errors include a stable code (for example,
`E_DECIMAL_PRECISION`), query/output context, the expression, the target's limit,
and a suggested remedy. `parse` remains backend-independent and can accept a
literal or expression that a particular compilation target cannot support.
See [backend semantic contracts](../internal/backend-contracts.md).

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

## `la repl`

```sh
la repl [--db <database>] [--native-adts] [--verbose]
```

Starts an interactive query session with editable input, arrow-key navigation,
and history for complete submissions (kept only until exit). The `la> ` prompt
starts a submission; pressing Enter without a final `;` continues at `... `.
A final semicolon outside strings/comments submits the accumulated input.
Trailing comments are allowed. The semicolon is REPL framing, not La syntax;
use one terminator for the entire submission, not between its declarations.

**Do not type or paste the `la>` or `...` prompts.** They are displayed by the
REPL, not part of La source. The examples below contain only text to enter.
Indentation is stylistic, not a validity requirement.

For a database containing `CUSTOMER`, start a fresh session and enter:

```la
type Customer = { CUSTOMER_ID: Int, NAME: String };
```

Then enter this query, pressing Enter after each line (or paste the whole block):

```la
table<Customer>("CUSTOMER")
    |> limit(5);
```

The first line continues at the `... ` prompt; the final `;` submits the query.
You can run the query again without repeating the type declaration. If
`Customer` is already defined in your session, skip the declaration above.

Successful `type`, `fn`, and `let` declarations remain available until exit.
Bindings are deferred queries, not materialized results. Duplicate declarations
are rejected, including reuse of a function name as a binding. Bare query
expressions execute only for the current submission; old queries are not
replayed. Standalone scalar evaluation is not supported.

The same DuckDB connection is used for every submission. Without `--db` it is
an empty in-memory database; type declarations do not create tables. Bindings
undergo type and catalog checks even when no query is executed. `--native-adts`
and `--verbose` behave as for `run`. SQL artifacts are not written by the REPL.

Errors return to the prompt without committing declarations from the failed
submission. This does not roll back database effects of earlier queries in a
multi-query submission. Ctrl-C clears pending input; Ctrl-D exits and discards
incomplete input. Source strings support the [documented escapes](syntax.md#strings);
escaped quotes and semicolons inside strings do not submit input.

If you accidentally paste a prompt or unwanted leading spaces, press Ctrl-C
to clear any pending input, then enter the source again without the prompts.
A duplicate-declaration error means that name is already
defined in the session; reuse it rather than declaring it again, or exit and
start a fresh session.

## Validation stages

The tool reports progress through applicable stages:

1. Syntax parsing.
2. Name and schema resolution.
3. Type and pipeline-shape checks.
4. DuckDB catalog checks (`compile` and `run`).
5. Backend semantic-contract checks (`compile` and `run`).
6. SQL emission.
7. SQL execution (`run` only).

`parse` is backend-independent. `compile`, `run`, and `repl` currently require DuckDB.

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
