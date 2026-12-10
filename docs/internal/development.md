# Development environment

This page is for contributors working from a La source checkout, not for
language users.

Build and run the project from the repository root:

```sh
cargo run -- parse examples/v0.la
cargo run -- run examples/v0.la examples/v0.duckdb
```

For a self-contained build that compiles DuckDB from source:

```sh
cargo run --features duckdb-bundled -- run examples/v0.la examples/v0.duckdb
```
