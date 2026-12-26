# Testing direction

La supports backend-independent scalar example tests through `la test` and
database-backed relation assertions through `assert`. Relational example tests
and property-based tests remain future work. The [roadmap](roadmap.md) records
their priority.

Example tests evaluate concrete values in a bounded, test-time La evaluator,
shared with compiler constant evaluation. They neither generate SQL nor open a
database. This is not a production runtime or a replacement database engine.
Defining a query remains separate from executing tests or scanning data.

## Example tests

An example test applies a function to supplied values and checks expectations.
The initial subset supports `Int`, `Bool`, and `String`, local bindings,
conditionals, comparisons, and user-defined scalar functions. See
[Write example tests](../how-to/write-example-tests.md) and the
[syntax reference](../reference/syntax.md#example-tests) for limits and semantics.

Test bodies are statically checked without running them. `la test` then executes
all tests in the requested file or directory. `parse`, `compile`, and `run` never execute test blocks. A
passing test establishes behavior for its concrete examples, not all inputs,
and does not establish that the SQL backend implements the same behavior.

`la test .` discovers test-bearing `.la` files recursively. This is runner-side
filesystem traversal, not a new language effect or runtime capability. Files
remain independent scopes and their tests run through the same bounded evaluator
as explicit file runs. See [test discovery](../reference/cli.md#example-tests)
for directory exclusions and error handling.

Relational tests are a later increment. They would need typed in-memory relation
fixtures and evaluation of relational operations, without introducing database
access. Unordered result comparisons should preserve duplicates; ordered
comparisons should be explicit. NULL and numeric semantics need to be specified
and matched to La's documented query behavior before extending the evaluator.

Separate compiler integration tests should compare evaluator and backend behavior
where supported. User tests remain backend-independent.

## Data assertions

A data assertion is distinct from a test's `expect`: `assert(predicate, "message")`
attaches a check to a relation and enforces it through SQL when a consuming query
executes. Only true passes; false and NULL fail. The entire input at the assertion's
pipeline position is checked before downstream filters or limits. An empty input
passes. Bindings stay deferred and unused bindings do not scan data.

The compiler extracts separate SQL preflights, executed before the result query
in one database snapshot. This prevents optimizer pruning in that query from
hiding failures. On success, assertions preserve rows, types, and ordering;
they do not establish refinement types. See
[Validate query data](../how-to/validate-query-data.md) for examples and SQL.

Examples include finding duplicate customer IDs, orders without customers,
negative balances, or discrepancies between independently computed totals.

These checks are explicitly requested through the assertion operator. They do not
install database constraints, turn schema declarations into validation scans, or add hidden scans
to ordinary queries. This is distinct from automatic input-data validation,
which remains deferred. Passing an assertion describes the data observed by that
check, not all possible datasets or future database states.

## Property-based tests

A property-based test would generate values and run reusable expectations through
the La evaluator. It is deferred while example tests are implemented. Relational
properties would additionally need generated input tables and relational
evaluation. Examples include filtering never increasing row count, applying
`distinct` twice giving the same result as applying it once, or two query
implementations producing equal results.

Generators should deliberately cover empty inputs, duplicates, NULLs, numeric
boundaries, and join multiplicities. Users need a way to express relevant input
constraints so generated cases reflect the property's assumptions.

Failures should include a reproducible seed and concrete input tables. Shrinking
should remove rows and simplify values while preserving both the failure and
the input constraints. Execution errors must be reported rather than silently
discarded; properties expecting errors need explicit expectations.

Passing means no counterexample was found in the generated cases, not that the
property has been proved. Example and property-based tests should share the
evaluator, result comparison, and failure reporting where practical.

## Verification boundaries

Bounded exhaustive checking and symbolic/SMT verification are not planned for
La's current direction. Their additional machinery and semantic encoding costs
are a poor fit compared with concrete example and property-based testing.
Native testing does not need a proof engine.

State-machine model checking is a better potential fit once La supports CRUD
operations: modeled insert, update, and delete transitions could be explored to
check invariants across states. It is deferred until that capability exists,
not part of the query-only testing design and not a commitment to add CRUD.

Language-user tests are also distinct from the compiler's own regression suite.
They complement compiler testing; neither passing user tests nor a passing
compiler suite proves that all queries are correct.
