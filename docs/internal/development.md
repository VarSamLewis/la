# Development environment

This page is for contributors working from a La source checkout, not for
language users.

## Build and run

Build and run the project from the repository root:

```sh
cargo run -- parse examples/v0.la
cargo run -- run examples/v0.la examples/v0.duckdb
```

A bare `cargo run -- examples/v0.la` is shorthand for `parse`.

For the shared-library environment supplied by this repository:

```sh
nix develop
python examples/setup_duckdb.py
cargo run -- compile --db examples/v0.duckdb examples/v0.la
cargo run -- run --db examples/v0.duckdb examples/v0.la
cargo run -- repl --db examples/v0.duckdb
```

The setup script recreates its output database; use it only on disposable sample
data. `examples/v0.duckdb` contains six customers (including one without sales),
eleven sales, and flattened/native invoice tables. Tutorial SQL instead creates
the separate `tutorial.duckdb` dataset with three customers and three sales.
The public [installation guide](../how-to/install-la.md) explains command installation.

For a self-contained build that compiles DuckDB from source:

```sh
cargo run --no-default-features --features duckdb-bundled -- run --db examples/v0.duckdb examples/v0.la
```

## Features

| Feature | Meaning |
| --- | --- |
| `duckdb-system` (default) | Links/downloads DuckDB's shared library; no C++ compile |
| `duckdb-bundled` | Compiles DuckDB's C++ source tree for a self-contained build |

## Test

Run the test suite:

```sh
cargo test
```

Backend-independent example-test and front-end coverage can also run without
the native DuckDB library:

```sh
cargo test --no-default-features
cargo run --no-default-features -- test examples/example-tests.la
```

The CLI has argument-parsing tests in `src/main.rs`; end-to-end behavior is
covered by `tests/cli.rs` and the example sources under `examples/`.
`tests/documentation.rs` executes tutorial SQL/source snippets and checks their
results, native/flattened ADT equivalence, and local documentation links. Keep
executable tutorial snippets in fenced `la`/`sql` blocks so these checks track
the published examples.

## Lint

Run Clippy and formatting checks:

```sh
cargo clippy --all-targets
cargo fmt --check
```

## Adding a relational operator

1. Add the surface syntax to `src/parser.rs` and the AST node to `src/ast.rs`.
2. Lower the new node in `src/lower.rs` to a `Relation` variant in
   `src/ir.rs`.
3. Add SQL lowering in `src/sql.rs` and ADT/physical mapping in
   `src/physical.rs` when relevant.
4. Add type/shape checks in `src/check.rs` and `src/validate.rs`.
5. Document the operator in `docs/reference/operators.md` and add an example
   under `examples/`.
6. Run `cargo test`, `cargo clippy`, and `cargo fmt --check`.

## Repository layout

SQL query shaping is shared in `src/sql.rs`. Target-specific rendering is exposed
through `SqlDialect` in `src/sql/dialect.rs`; `DuckDbDialect` is the only current
implementation. Library callers can select a dialect explicitly with
`sql::compile_query_with_dialect`, while existing compilation APIs default to
DuckDB. See [backend contracts](backend-contracts.md#sql-dialect-boundary) for the
adapter responsibilities and remaining SQLite work. Dialect regression tests
live in `tests/sql_dialects.rs` and do not require a native database library.

CLI arguments and help are implemented directly in `src/main.rs` using
`std::env::args`; there is no CLI argument-parsing dependency. `rustyline` provides
the REPL editor, while `winnow` parses La source, not command-line arguments.

Native test discovery and execution live in `src/testing.rs`: `run_path` traverses
directories, the shared parser identifies test declarations, and test-bearing
sources go through `check::check_source_quiet` before evaluation. Files without
tests are skipped after syntax parsing. `src/eval.rs` supplies the bounded scalar
evaluator used both by tests and compiler constant evaluation; SQL query
execution remains in the backend. `tests/test-discovery.rs` covers recursive
discovery, exclusions, file isolation, combined reporting, and CLI exit status.

- `src/` — compiler: parser, AST, checking, validation, IR, lowering, SQL
  emission, DuckDB backend, shared scalar evaluator, example-test runner, CLI.
- `examples/` — runnable La sources used by docs and tests.
- `docs/` — public (Diátaxis) and internal documentation.
- `tests/` — integration tests (CLI).
- `target/` — build artifacts and generated SQL output (`target/<name>.sql`).

Generated SQL from `compile` and `run` is written beneath `target/`, named
after the La source file (for example, `target/v0.sql`).
