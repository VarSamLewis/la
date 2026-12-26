# Validate query data

Use `assert` on a relation to reject invalid data without removing rows:

```la
type Sale = { SALE_ID: Int, AMOUNT: Decimal }

let sales = table<Sale>("SALES")
|> assert(.AMOUNT >= 0, "Sale amount must be non-negative")

sales |> order_by(.SALE_ID) |> limit(10)
```

Save this as `sales.la` and run it against your database:

```sh
la run --db data.duckdb sales.la
```

The assertion checks every row in SALES, even though the final query returns at
most ten rows. A violating amount raises an execution error containing the
message, and the result query does not run. If the check passes, all rows remain
available with their original types and ordering; no database constraint is
installed.

`la parse sales.la` checks the predicate's type. `la compile --db data.duckdb sales.la`
also checks catalog/contracts and emits SQL, but does not scan stored values.
The included [`examples/assertions.la`](../../examples/assertions.la) demonstrates
both a passing assertion and an intentionally failing one; see below before
running the whole file.

## Run the intentional failure example

Against the prepared example database, run from the repository root:

```sh
la run examples/assertions.la examples/v0.duckdb
```

The first query requires non-negative sale amounts. The second deliberately
requires every amount to be below 10, which is false for the sample data. It
exits 1 and reports the message once:

```text
[FAIL] Execution
examples/assertions.la: error: [exec] query 2: assertion failed: Intentional failure: every sale must be below 10
```

Comment out the final query to run only the passing example. `run` displays result
tables only after every query succeeds, so a later failure also suppresses the
display of earlier results. A predicate evaluation error, such as arithmetic
overflow, is reported as `assertion evaluation failed` with its cause rather than
as a false predicate; bound values remain omitted from diagnostics.

## Choose the validation boundary

An assertion checks its input at its pipeline position. Put a filter **before**
the assertion if only that subset should be validated. A filter after it cannot
hide a failure. Bindings remain deferred: an unused asserted binding does not
scan data, and declaring one in the REPL does not execute its checks.

The predicate accepts Bool or Bool?; true passes, false and NULL fail. Use an
explicit null policy if missing values are acceptable, such as
`coalesce(.AMOUNT >= 0, true)` for a nullable amount. An empty input passes. To
require rows to exist, aggregate with `count()` first and assert that the output
count is positive. Do not put aggregate calls directly in the assertion predicate.

The message is a required literal string, escaped as SQL data. Predicates can
use ordinary typed query parameters; parameters needed only by assertions are
still required at execution and included in the generated manifest. They are
driver-bound, never interpolated into SQL.

## SQL translation

Conceptually, the example is compiled into this script (actual SQL includes
resolved aliases and canonical numeric conversions):

```sql
BEGIN TRANSACTION;

SELECT CASE WHEN EXISTS (
    SELECT 1
    FROM SALES
    WHERE CASE WHEN AMOUNT >= 0 THEN FALSE ELSE TRUE END
) THEN error('assertion failed: Sale amount must be non-negative')
  ELSE TRUE END AS la_assertion_passed;

SELECT SALE_ID, AMOUNT
FROM SALES
ORDER BY SALE_ID ASC NULLS LAST
LIMIT 10;

COMMIT;
```

The CASE in WHERE deliberately treats a NULL predicate as a violation. The
standalone preflight returns true even for an empty table, or throws an error
when a violating row exists. La executes it before the consuming SELECT rather
than relying on an inline error expression that an optimizer could prune.

`run` and REPL execution fetch the preflight result and final result in the same
transaction/snapshot. They hide successful check result sets, return only query
results, and roll back their internal transaction on failure. Validation can
require extra scans; it does not materialize or cache the binding. Each consuming
query validates again. Upstream limits should have a deterministic ordering if
the selected rows matter.

For embedding, use `sql::compile_query` or the DuckDB backend's `compile_query`,
then `run_query`. `CompiledQuery.sql` and `emit_sql` include the entire SQL script,
not just a SELECT. An application executing the raw script must stop on failure
and roll back an unfinished transaction; executing only `result_sql()` skips the
preflights and is not equivalent. The initial DuckDB runner requires no active
caller transaction for asserted queries; it refuses nesting rather than taking
ownership of or rolling back your transaction.

This is database validation, not a backend-independent example test or a type
refinement. See [assertion semantics](../reference/operators.md#assertions) and
[Testing direction](../explanation/testing.md).
