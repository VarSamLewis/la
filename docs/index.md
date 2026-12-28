# La documentation

This documentation follows the [Diátaxis](https://diataxis.fr/) approach.

La is a typed, functional query language that compiles relational pipelines to
SQL for DuckDB and a conservative SQLite subset. Start with the overview or
follow the tutorials to run a query.

## Overview and design

- [Feature overview and scope](explanation/overview.md) — supported capabilities,
  intentional boundaries, and how compilation works.
- [Roadmap](explanation/roadmap.md) — stabilization gate, priorities, and deferred work.
- [Testing direction](explanation/testing.md) — native example tests, data
  assertions, future property-based tests, and verification boundaries.
- [Why query types include missing values](explanation/type-system-and-nullability.md)
  — rationale and worked examples.

## Tutorials

- [From an empty file to SELECT 1](tutorial/hello-world.md) — your first query.
- [Prepare the tutorial database](tutorial/prepare-sample-database.md) — shared sample data.
- [Joins and per-customer revenue](tutorial/joins-and-revenue.md) — aggregation
  including customers without sales.
- [Test a scalar function](tutorial/example-tests.md) — check concrete examples
  without a database.
- [Query sales from Python](tutorial/query-from-python.md) — typed parameters,
  cursor rows, and a single-sale lookup against SQLite.
- [Query sales from JavaScript or TypeScript](tutorial/query-from-node.md) — the
  same La queries with async execution, object rows, and BigInt IDs.

## How-to guides

- [Install La](how-to/install-la.md) — install the command or use a checkout.
- [Write reusable functions](how-to/write-reusable-functions.md) — scalar
  calculations and relational transformations.
- [Write example tests](how-to/write-example-tests.md) — expectations, discovery,
  failures, and supported evaluation.
- [Validate query data](how-to/validate-query-data.md) — relation assertions and
  their SQL execution boundary.
- [Use the REPL](how-to/use-the-repl.md) — interactive workflow and troubleshooting.
- [Use native ADTs](how-to/use-native-adts.md) — create and query native/flattened storage.
- [Bind application values safely](how-to/bind-query-parameters.md) — native
  Python/Node parameter types, repeated queries, and injection-safe binding.
- [Fetch results and handle errors](how-to/handle-binding-results.md) — lookup
  misses, cursor consumption, JSON values, errors, and connection cleanup.

## Reference

- [Syntax and expressions](reference/syntax.md) — grammar, formatting, and a
  [glossary](reference/syntax.md#glossary).
- [Types and schemas](reference/types.md) — canonical type and numeric contracts.
- [Relational operators](reference/operators.md) — pipelines, joins, aggregates, and ordering.
- [CLI](reference/cli.md) — arguments, commands, outputs, and exit codes.
- [Python API](reference/python.md) — SQLite-style connections, cursors, and typed parameters.
- [JavaScript and TypeScript API](reference/javascript.md) — async Node.js queries and exact values.

## Contributor documentation

- [Development](internal/development.md) — build, test, and repository setup.
- [Run the binding examples](internal/binding-examples.md) — SQLite-only Python/Node builds,
  an existing sample database, matching output, and single-row ID lookups.
- [Python bindings](internal/python-bindings.md) — PyO3 development, tests, and wheel builds.
- [JavaScript bindings](internal/javascript-bindings.md) — napi-rs development, tests, and packaging.
- [Example databases](internal/example-databases.md) — prepare both sample files
  and run the SQLite/DuckDB smoke tests.
- [Typed IR](internal/ir.md) — planning representation.
- [Physical lowering](internal/lowering.md) — logical-to-storage mapping.
- [Backend contracts](internal/backend-contracts.md) — capability and numeric checks.
- [SQLite backend development](internal/sqlite-backend.md) — CLI and library adapter,
  supported subset, and remaining integration work.
- [Documentation requirements](internal/documentation-requirements.md) — writing guidelines.
