# Run an example against the bundled database

From the repository root, choose an example and run it with the bundled DuckDB
fixture:

```bash
nix develop -c cargo run -- run examples/revenue_function.la examples/v0.duckdb
```

The command checks the source, validates its referenced tables against the
database, emits SQL, and executes the query. The result should show customer
revenue, with customer `5` first and `111.990` as the top total.

To run a different example, replace `examples/revenue_function.la` with another
`.la` file in `examples/`. To inspect the generated SQL, open
`target/revenue_function.sql`. For a syntax-only check that does not need a
database, use:

```bash
nix develop -c cargo run -- parse examples/revenue_function.la
```

See [CLI commands](../reference/cli.md) for build options and command details.
