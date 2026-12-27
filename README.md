# La

La is a small, statically checked functional query language that compiles
relational pipelines to DuckDB SQL. It provides schemas, reusable functions,
and composable query operators while relying on DuckDB to execute and optimize
the generated SQL. La does not currently provide a general-purpose runtime or
generate table-creation/migration DDL.
Native scalar example tests use a bounded test-time evaluator without a database.
Explicit relation assertions validate query data through SQL before results are returned.

> La is an early compiler prototype. The current implementation targets DuckDB;
> consult the [feature overview](docs/explanation/overview.md) for limitations.

See the [feature overview](docs/explanation/overview.md) for the supported feature
list and [roadmap](docs/explanation/roadmap.md) for priorities and deferred work.
The current scope is query-only, with DuckDB stabilization ahead of additional
backends or language expansion.

DuckDB and SQLite are included in normal builds. Choose the engine explicitly
with `la run sqlite query.la data.db` (or `duckdb`); omitting it keeps the DuckDB
default. SQLite supports a conservative subset, not full numeric parity.
See [SQLite backend development](docs/internal/sqlite-backend.md).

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

La requires Rust, Cargo, and a C toolchain. The default build includes bundled
SQLite and the DuckDB system/shared library feature configured by the crate:

```sh
cargo build
```

To compile DuckDB from source for a bundled build:

```sh
cargo build --no-default-features --features duckdb-bundled
```

To build and exercise the SQLite adapter without DuckDB:

```sh
cargo run --no-default-features --features sqlite-backend --example sqlite-backend
```

The example initializes its own in-memory database. Ordinary CLI table queries
require an existing, externally initialized database.

## Use the CLI

To install or update the `la` executable from this checkout:

```sh
cargo install --path . --locked --force
la --help
la test --help
```

Ensure `~/.cargo/bin` is on your `PATH`. Reinstall after updating the checkout;
`cargo build` and `cargo run` do not update an already installed `la` executable.
See [installation](docs/how-to/install-la.md) for details.

From the checkout, the equivalent commands use `cargo run --`:

```sh
# Parse and type-check without opening a database
cargo run -- parse examples/v0.la

# Run scalar example tests without a database
cargo run -- test examples/example-tests.la

# Discover and run example tests recursively
cargo run -- test .

# Compile against a DuckDB catalog and emit SQL
cargo run -- compile --db examples/v0.duckdb examples/v0.la

# Compile and execute a query
cargo run -- run --db examples/v0.duckdb examples/v0.la

# Prepare the example databases, then test SQLite
python examples/setup_example_dbs.py
cargo run -- run sqlite examples/hello.la examples/v0.sqlite

# Execute with an external, typed value (bound separately from SQL)
cargo run -- run --db examples/v0.duckdb --param minimum_amount=100.00 examples/parameterized-query.la

# Start a stateful interactive query session (submit with a final semicolon)
cargo run -- repl --db examples/v0.duckdb
```

A bare `cargo run -- examples/v0.la` is shorthand for `parse`.

The compiler writes generated SQL to `target/<source-name>.sql`. Use
`cargo run -- --help` or see the [CLI reference](docs/reference/cli.md) for
commands and options. A sample database can be prepared with
[`examples/setup_example_dbs.py`](examples/setup_example_dbs.py), which creates
`examples/v0.duckdb` and `examples/v0.sqlite`. To prepare only SQLite without
the DuckDB CLI, use `python examples/setup_example_dbs.py --sqlite-only`.
Setup replaces disposable sample databases. SQLite's sales amounts use approximate
REAL storage, not Decimal; the Decimal-based `v0.la` remains a DuckDB example.

With an installed `la`, the SQLite smoke test is:

```sh
la run sqlite examples/hello.la examples/v0.sqlite
```

It returns `value = 1`. See [example database setup](docs/internal/example-databases.md)
for both engines, SQLite-only preparation, and custom output paths.

## Python bindings

The PyO3-based Python package provides SQLite-style connections and cursors:

```python
import la

with la.connect("data.sqlite", backend="sqlite") as connection:
    cursor = connection.execute('''
        type Customer = { CUSTOMER_ID: Int, NAME: String }
        table<Customer>("CUSTOMER") |> order_by(.CUSTOMER_ID)
    ''')
    rows = cursor.fetchall()
```

Queries use existing databases and return typed tuple rows. Named parameter
dictionaries, cursor iteration, and column metadata are supported. The default
package build includes SQLite; DuckDB is optional. See the [Python API](docs/reference/python.md)
and [binding development guide](docs/internal/python-bindings.md).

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
| `parameterized-query.la` | Typed external values supplied with `--param`, using database parameter binding. |
| `example-tests.la` | Backend-independent scalar tests with local bindings and Boolean expectations. |
| `assertions.la` | Passing and intentionally failing SQL assertion queries. The second query exits 1 on the sample database. |

## Documentation

- [Tutorials](docs/tutorial/hello-world.md) — learn by doing
- [Install La](docs/how-to/install-la.md) — install the command or use a checkout
- [REPL guide](docs/how-to/use-the-repl.md) — interactive workflow and troubleshooting
- [Reusable functions](docs/how-to/write-reusable-functions.md) — scalar and relational functions
- [Example tests](docs/how-to/write-example-tests.md) — backend-independent scalar tests and directory discovery
- [Data assertions](docs/how-to/validate-query-data.md) — explicit validation through SQL
- [Syntax and expressions](docs/reference/syntax.md) — language rules and glossary
- [CLI reference](docs/reference/cli.md) — arguments, commands, and outputs
- [Example databases](docs/internal/example-databases.md) — prepare and test the repository's DuckDB and SQLite samples
- [Feature overview and scope](docs/explanation/overview.md) — supported features and boundaries
- [Roadmap](docs/explanation/roadmap.md) — priorities, stabilization gate, and deferred work

See [docs/index.md](docs/index.md) for the full documentation index.

## Tests

For language-level example tests, see [Write example tests](docs/how-to/write-example-tests.md):

```sh
la test examples/example-tests.la
la test .
```

Directory discovery runs all tests in regular `.la` files recursively. It skips
hidden entries, `target`, `node_modules`, and symlinks. Files are independent;
there is no cross-file declaration sharing or test-name filtering.

The initial test evaluator supports `Int`, `Bool`, and `String` scalar logic,
not relational queries, Decimal/Float operations, division, NULLs, or property
generation. Database checks instead use `|> assert(predicate, "message")` in
ordinary query pipelines; they do not run through `la test`.

To run the compiler's Rust regression suite:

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
