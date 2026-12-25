# La documentation

La is a typed, functional query language that compiles relational pipelines to
DuckDB SQL. Start with the overview or follow the tutorials to run a query.

## Overview and design

- [Feature overview and scope](explanation/overview.md) — supported capabilities,
  intentional boundaries, and how compilation works.
- [Roadmap](explanation/roadmap.md) — stabilization gate, priorities, and deferred work.
- [Why query types include missing values](explanation/type-system-and-nullability.md)
  — rationale and worked examples.

## Tutorials

- [From an empty file to SELECT 1](tutorial/hello-world.md) — your first query.
- [Prepare the tutorial database](tutorial/prepare-sample-database.md) — shared sample data.
- [Joins and per-customer revenue](tutorial/joins-and-revenue.md) — aggregation
  including customers without sales.

## How-to guides

- [Install La](how-to/install-la.md) — install the command or use a checkout.
- [Write reusable functions](how-to/write-reusable-functions.md) — scalar
  calculations and relational transformations.
- [Use the REPL](how-to/use-the-repl.md) — interactive workflow and troubleshooting.
- [Use native ADTs](how-to/use-native-adts.md) — create and query native/flattened storage.

## Reference

- [Syntax and expressions](reference/syntax.md) — grammar, formatting, and a
  [glossary](reference/syntax.md#glossary).
- [Types and schemas](reference/types.md) — canonical type and numeric contracts.
- [Relational operators](reference/operators.md) — pipelines, joins, aggregates, and ordering.
- [CLI](reference/cli.md) — arguments, commands, outputs, and exit codes.

## Contributor documentation

- [Development](internal/development.md) — build, test, and repository setup.
- [Typed IR](internal/ir.md) — planning representation.
- [Physical lowering](internal/lowering.md) — logical-to-storage mapping.
- [Backend contracts](internal/backend-contracts.md) — capability and numeric checks.
- [Documentation requirements](internal/documentation-requirements.md) — writing guidelines.
