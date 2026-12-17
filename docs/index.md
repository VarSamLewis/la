# La documentation

La is a small typed, functional language that compiles queries to DuckDB SQL.
Choose a page based on what you want to do:

## Quick start

| Goal | Page |
| --- | --- |
| Write and run your first La query | [Tutorial: From an empty file to `SELECT 1`](tutorial/hello-world.md) |
| Create the shared tutorial database | [Tutorial: Prepare the tutorial database](tutorial/prepare-sample-database.md) |
| Join tables and aggregate per-customer revenue | [Tutorial: Joins and per-customer revenue](tutorial/joins-and-revenue.md) |
| Write a reusable scalar function | [How-to: Write a scalar function](how-to/write-a-scalar-function.md) |
| Filter rows with a reusable relational function | [How-to: Filter rows with a reusable function](how-to/filter-with-a-function.md) |
| Use native DuckDB `STRUCT` columns for ADTs | [How-to: Use native ADTs](how-to/use-native-adts.md) |
| Look up language syntax | [Reference: Syntax and expressions](reference/syntax.md) |
| Look up types and schemas | [Reference: Types and schemas](reference/types.md) |
| Look up relational operators | [Reference: Relational operators](reference/operators.md) |
| Look up CLI commands and options | [Reference: CLI reference](reference/cli.md) |
| Understand how La turns a query into SQL | [Explanation: How La turns a query into SQL](explanation/compile-to-sql.md) |
| Understand La's type system and nullability | [Explanation: Type system and nullability](explanation/type-system-and-nullability.md) |

## Tutorials — learn by doing

- [Prepare the tutorial database](tutorial/prepare-sample-database.md) — create
  the shared `tutorial.duckdb` file used by the other tutorials.
- [From an empty file to `SELECT 1`](tutorial/hello-world.md) — create and run
  a tiny La query.
- [Joins and per-customer revenue](tutorial/joins-and-revenue.md) — join two
  tables, group, aggregate, and sort the results.

## How-to guides — accomplish a task

- [Filter rows with a reusable function](how-to/filter-with-a-function.md).
- [Write a scalar function](how-to/write-a-scalar-function.md).
- [Use native DuckDB `STRUCT` columns for ADTs](how-to/use-native-adts.md).

## Reference — look up details

- [Language and CLI reference](reference/index.md) — current syntax, commands,
  and feature-status links.
- [Syntax and expressions](reference/syntax.md).
- [Types and schemas](reference/types.md).
- [Relational operators](reference/operators.md).
- [CLI reference](reference/cli.md).

## Explanation — understand the design

- [How La turns a query into SQL](explanation/compile-to-sql.md).
- [Type system and nullability](explanation/type-system-and-nullability.md).

Internal documentation: [status](internal/status.md), [IR](internal/ir.md),
[backend semantic contracts](internal/backend-contracts.md),
[lowering](internal/lowering.md), [development setup](internal/development.md),
[documentation requirements](internal/documentation-requirements.md), and
[project plan](internal/plan.md).
