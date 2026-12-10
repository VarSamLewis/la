# La documentation


La is a small typed, functional language that compiles queries to DuckDB SQL.
Choose a page based on what you want to do:

## Tutorials — learn by doing

- [Prepare the tutorial database](tutorial/prepare-sample-database.md) — create
  the shared `tutorial.duckdb` file used by the other tutorials.
- [From an empty file to `SELECT 1`](tutorial/hello-world.md) — create and run
  a tiny La query.

## How-to guides — accomplish a task

- [Filter rows with a reusable function](how-to/filter-with-a-function.md).

## Reference — look up details

- [Language and CLI reference](reference/index.md) — current syntax, commands, and
  feature-status links.

## Explanation — understand the design

- [How La turns a query into SQL](explanation/compile-to-sql.md).

Internal documentation: [status](internal/status.md), [IR](internal/ir.md),
[lowering](internal/lowering.md), [development setup](internal/development.md),
[documentation requirements](internal/documentation-requirements.md), and
[project plan](internal/plan.md).
