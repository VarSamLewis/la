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

For a self-contained build that compiles DuckDB from source:

```sh
cargo run --features duckdb-bundled -- run examples/v0.la examples/v0.duckdb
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

The CLI has argument-parsing tests in `src/main.rs`; end-to-end behavior is
covered by `tests/cli.rs` and the example sources under `examples/`.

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

- `src/` — compiler: parser, AST, checking, validation, IR, lowering, SQL
  emission, DuckDB backend, CLI.
- `examples/` — runnable La sources used by docs and tests.
- `docs/` — public (Diátaxis) and internal documentation.
- `tests/` — integration tests (CLI).
- `target/` — build artifacts and generated SQL output (`target/<name>.sql`).

Generated SQL from `compile` and `run` is written beneath `target/`, named
after the La source file (for example, `target/v0.sql`).
