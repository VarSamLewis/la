# La

La is a small, statically checked functional query language that compiles
relational pipelines to DuckDB SQL. It provides schemas, reusable functions,
and composable query operators while relying on DuckDB to execute and optimize
the generated SQL. La does not currently provide a general-purpose runtime or
generate table-creation/migration DDL.

> La is an early compiler prototype. The current implementation targets DuckDB;
> consult the [feature status](docs/internal/status.md) for limitations.

## Language at a glance

La treats data as something that flows through composable transformations:

```la
type Sale = {
    id: Int,
    customer_id: Int,
    amount: Decimal
}

table<Sale>("SALES")
|> filter(.amount > 0)
|> group_by(.customer_id)
|> aggregate {
    sale_count = count(),
    total_amount = sum(.amount)
}
|> order_by(desc(.total_amount))
```

Key ideas:

- **Declarative** — describe what should happen to data, not how to execute it.
- **Type-safe** — record schemas, algebraic data types, pattern matching, and
  explicit nullability are checked before SQL is emitted.
- **Relational** — tables, records, and relational transformations are first-class.
- **Minimal** — a small language specification; execution is delegated to DuckDB.
- **Composable** — named scalar and relational functions inline into the caller's
  plan; they are not registered as database UDFs.

La compiles queries to SQL; it does not execute them until `la run` (or another
explicit execution boundary). A La schema declaration describes the shape La
expects from a table — it does not create tables or install database constraints.

## Build

La requires Rust and Cargo. The default build uses the DuckDB system/shared
library feature configured by the crate:

```sh
cargo build
```

To compile DuckDB from source for a bundled build:

```sh
cargo build --no-default-features --features duckdb-bundled
```

## Use the CLI

```sh
# Parse and type-check without opening a database
cargo run -- parse examples/v0.la

# Compile against a DuckDB catalog and emit SQL
cargo run -- compile --db examples/v0.duckdb examples/v0.la

# Compile and execute a query
cargo run -- run examples/v0.la examples/v0.duckdb

# Start a stateful interactive query session (submit with a final semicolon)
cargo run -- repl --db examples/v0.duckdb
```

A bare `cargo run -- examples/v0.la` is shorthand for `parse`.

The compiler writes generated SQL to `target/<source-name>.sql`. Use
`cargo run -- --help` or see the [CLI reference](docs/reference/cli.md) for
commands and options. A sample database can be prepared with
[`examples/setup_duckdb.py`](examples/setup_duckdb.py).

## Example programs

The [`examples/`](examples/) directory contains runnable La sources:

| Example | What it shows |
| --- | --- |
| `hello.la` | Tiny pipeline: select a constant and limit to one row. |
| `v0.la` | Left join, grouping, and per-customer aggregation. |
| `revenue_function.la` | Composable relational functions (filter then aggregate). |
| `scalar_functions.la` | Pure scalar functions expanded into SQL `CASE` expressions. |
| `select_order_limit.la` | Projection, ordering, and limiting. |
| `where_and_literals.la` | Boolean predicates, string literals, ordering. |
| `payload_adt.la` | Payload ADTs, nested matches, and constructor expressions. |
| `payload_adt_native.la` | Native DuckDB `STRUCT` ADT representation via `--native-adts`. |
| `filter.la` | Reusable relational function over a table. |
| `generic_rows.la` | Structurally inferred row function applied to two shapes. |
| `inner_join.la` | Inner join between two tables. |
| `function_values.la` | Function values specialized at call sites. |

## Documentation

- [Tutorials](docs/tutorial/hello-world.md) — learn by doing
- [How-to guides](docs/how-to/filter-with-a-function.md) — accomplish a task
- [Language and CLI reference](docs/reference/index.md) — syntax, types, operators, commands
- [Explanation](docs/explanation/compile-to-sql.md) — how La turns a query into SQL
- [Feature status](docs/internal/status.md) — current implementation boundaries
- [Project direction and roadmap](docs/internal/plan.md) — future direction

See [docs/index.md](docs/index.md) for the full documentation index.

## Tests

```sh
cargo test
```

## License

No license has been specified yet.

## Contributing

La is a prototype and contributions are welcome. See
[docs/internal/development.md](docs/internal/development.md) for build, test,
and contributor guidance. All public documentation follows the Diátaxis
categories described in
[docs/internal/documentation-requirements.md](docs/internal/documentation-requirements.md).
