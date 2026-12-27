# Python binding development

## Layout

- `src/execution.rs`: language-neutral compile/execute API and typed results.
- `src/backend/`: typed row extraction alongside existing CLI rendering.
- `bindings/python/src/lib.rs`: PyO3 native extension, value conversions, exceptions.
- `bindings/python/python/la/`: SQLite-style public Python wrapper.
- `bindings/python/tests/`: Python integration tests.

The PyO3 crate is a workspace member; the root remains the default Cargo member,
so ordinary CLI development does not require Python or compile PyO3. There is no
C ABI or dependency on Python in the compiler library.

## Develop locally

Python 3.10 or newer, Rust/Cargo, a C toolchain, and maturin are required.
From the repository root:

```sh
python -m venv bindings/python/.venv
source bindings/python/.venv/bin/activate
python -m pip install 'maturin>=1.10,<2'
maturin develop --manifest-path bindings/python/Cargo.toml
python -m unittest discover -s bindings/python/tests -v
```

This builds the default SQLite-only extension, with bundled SQLite. The local
distribution name is `la-query`; its import name is `la`. The package is not
assumed to be published to a package index.

The integration tests create disposable existing databases through Python's
`sqlite3`. Tests for backends not built into the extension are skipped.

## Run the SQLite example

With the extension installed and `examples/v0.sqlite` already prepared:

```sh
python examples/python_bindings.py
```

The script reads existing sales, prints a table, and fetches one sale by a bound
ID using `fetchone()`. Its output matches the JavaScript and TypeScript scripts.
It does not initialize or replace the database. Amounts are La Float values from
SQLite REAL storage; filtering uses Int IDs, not unsupported Float comparisons.
For initial installation without editable development, optional database setup,
and the exact expected output, see [run the binding examples](binding-examples.md).

## DuckDB

To include both SQLite and the repository's shared-library DuckDB backend:

```sh
maturin develop --manifest-path bindings/python/Cargo.toml --features duckdb-system
python -m pip install duckdb
python -m unittest discover -s bindings/python/tests -v
```

The separate Python `duckdb` dependency is only used to prepare test fixtures;
the La extension executes through the Rust DuckDB backend, not that package.
The fixture package must use a compatible DuckDB file format. Without it, DuckDB
Python tests are skipped even when that backend is built. Rust typed-execution
tests cover both adapters without this Python dependency.

Shared-library builds require DuckDB and its C++ runtime to be discoverable by
the platform's dynamic loader. In the repository's Nix environment, use its
development shell to supply the C++ runtime, as for ordinary Rust backend tests.

## Wheels and source distributions

```sh
maturin build --release --manifest-path bindings/python/Cargo.toml --out bindings/python/dist
maturin sdist --manifest-path bindings/python/Cargo.toml --out bindings/python/dist
```

These commands build for the current Python/platform. A wheel installation does
not require Rust. Source installations do require Rust and a C toolchain.
Use a suitable manylinux/macOS/Windows build environment for distributable wheels;
a local Linux wheel is not automatically portable across Linux distributions.

SQLite-only wheels are the default. To compile DuckDB from source into the
extension rather than depend on a separate DuckDB shared library:

```sh
maturin build --release --manifest-path bindings/python/Cargo.toml --features duckdb-bundled --out bindings/python/dist
```

This retains bundled SQLite too. DuckDB source builds require a C++ toolchain
and substantially more build time. Platform C/C++ runtime dependencies still
need the usual wheel audit/repair. Never distribute a development shared-library
wheel assuming that users already have its native dependencies.

## Rust checks

```sh
cargo fmt --all -- --check
cargo check -p la-python
cargo check -p la-python --features duckdb-system
cargo test
cargo test --no-default-features --features sqlite-backend
```

The Rust regression tests ensure shared compilation and CLI rendering retain
their previous behavior. `tests/execution.rs` checks typed execution directly.

## Current boundaries

The wrapper enforces creating-thread use before entering the unsendable PyO3
connection. Keep the wrapper and native connection owned and finalized in that
thread. Queries currently hold the GIL; streaming, cancellation, and GIL-free
execution require a separate threading/ownership design rather than simply
marking backend objects thread-safe.

Results are buffered twice briefly (Rust values, then Python tuples), so large
queries should project/limit results appropriately. Preserve exact decimal
transport and value-redacted diagnostics when extending conversions.
