# La

La is a small, statically checked functional query language that compiles
relational pipelines to DuckDB SQL. It provides schemas, reusable functions,
and composable query operators while relying on DuckDB to execute and optimize
the generated SQL. La does not currently provide a general-purpose runtime or
generate table-creation/migration DDL.

> La is an early compiler prototype. The current implementation targets DuckDB;
> consult the [feature status](docs/internal/status.md) for limitations.

## Example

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
```

The compiler writes generated SQL to `target/<source-name>.sql`. Use
`cargo run -- --help` or see the [CLI reference](docs/reference/cli.md) for
commands and options. A sample database can be prepared with
[`examples/setup_duckdb.py`](examples/setup_duckdb.py).

## Documentation

- [Tutorials](docs/tutorial/hello-world.md)
- [Language and CLI reference](docs/reference/index.md)
- [Feature status](docs/internal/status.md)
- [Project direction and roadmap](docs/internal/plan.md)

## Tests

```sh
cargo test
```

## License

No license has been specified yet.
