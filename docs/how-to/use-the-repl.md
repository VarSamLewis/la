# Use the REPL

The REPL keeps a backend connection and successful declarations while you explore
queries. First [prepare a database](../tutorial/prepare-sample-database.md), then:

```sh
la repl --db tutorial.duckdb
```

The positional form `la repl tutorial.duckdb` also works and defaults to DuckDB.
For an existing SQLite database, use `la repl sqlite data.db`; explicit DuckDB
selection is `la repl duckdb tutorial.duckdb`. File names and extensions do not
select an engine. Both drivers are included in normal builds; SQLite has a
[conservative supported subset](../internal/sqlite-backend.md).
`--native-adts` requires native DuckDB ADT storage and is rejected with SQLite;
`--verbose` enables diagnostic logs. Without a database path,
the session starts with an empty in-memory database. Type declarations do not
create tables; use an externally initialized file for table queries.

## Enter a submission

The `la> ` and `... ` prompts are displayed by the REPL; do not paste them.
Enter this declaration, including the final semicolon:

```la
type Customer = { CUSTOMER_ID: Int, NAME: String };
```

Then enter a query:

```la
table<Customer>("CUSTOMER")
|> order_by(.CUSTOMER_ID)
|> limit(5);
```

Enter without a final `;` continues at `... `. A final semicolon **outside**
strings/comments submits the accumulated source. Trailing comments are allowed;
escaped quotes and semicolons inside strings do not end the submission.
Use one terminator for the whole submission, not between its declarations.
The semicolon is REPL framing: ordinary `.la` files do not use it.

Indentation is stylistic, not a validity requirement. Up/down arrows edit session
history; history is kept only until exit. Ctrl-C clears pending input. Ctrl-D
exits and discards incomplete input.

## Bind query parameters

Declare a parameter in a normal submission:

The following Decimal example uses DuckDB. With SQLite, use supported Int, Bool,
String, or finite Float parameters instead.

```la
param minimum_amount: Decimal;
```

Then set its value using a command on its own line, without a semicolon:

```text
:param minimum_amount=100.00
```

Use `minimum_amount` in subsequent queries. Repeat `:param` to replace its value;
`:unset minimum_amount` removes the value without removing its declaration.
The parameter must already be declared, and an invalid replacement leaves the
previous value intact. Missing values are reported before any query in a
submission executes. Value syntax matches [`--param`](../reference/cli.md#parameter-values).

Values are separate session state, not source constants. Binding commands are
not added to REPL history. Commands are accepted only at an empty `la>` prompt,
not within a pending multiline submission. Results can still display values if
the query selects them.

## State and errors

Successful `type`, `fn`, `param`, and `let` declarations remain available. Bindings are
deferred query plans, not materialized rows. Bare queries execute only in the
current submission; previous queries are not replayed. Standalone scalar
evaluation is not supported.

Duplicate declarations are rejected, including reuse of a function name as a
binding. Bindings pass type and catalog checks even without executing a query.
Submission errors return to the prompt without committing that submission's
declarations; previously accepted declarations remain intact.

**Declaration rollback is not database rollback.** A multi-query submission is
not automatically wrapped in a database transaction. If a later query fails,
earlier database effects are not undone. The same connection remains open.

## Troubleshooting

| Symptom | What to do |
| --- | --- |
| The prompt stays at `... ` | Finish the submission with `;` outside strings/comments, or Ctrl-C to discard it. |
| Syntax error after pasting an example | Remove `la>`/`...` prompts; use one final terminator and check string/comment closure. |
| Duplicate declaration | Reuse the existing name, choose a new name, or start a fresh session. |
| Table not found in `:memory:` | Prepare a file externally and restart with `--db`; schemas do not initialize tables. |
| Native ADT layout required | Create compatible STRUCT storage, or omit `--native-adts` to allow flattened storage. |
| Backend semantic-contract error | Follow the diagnostic's reason/remedy; La does not silently weaken the required semantics. |

See [CLI reference](../reference/cli.md) for arguments/exit codes and
[source syntax](../reference/syntax.md) for lexical rules.
