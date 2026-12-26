# Install the La command

La is an early Rust compiler prototype. There is no packaged release or
prebuilt-download workflow specified here. To install a command from a source
checkout, with Rust/Cargo, a C toolchain, and the required DuckDB library available, run from
the repository root:

```sh
cargo install --path . --locked
la --version
la --help
```

Ensure Cargo's binary directory is on your executable search path. For dependency
setup, Nix development shells, and bundled/shared-library build choices, see the
[development guide](../internal/development.md).
The normal build includes DuckDB and SQLite; no extra build options are needed
to select either at runtime.

## Update an installed command

After updating the source checkout, reinstall from the repository root:

```sh
cargo install --path . --locked --force
la test --help
```

Cargo normally installs to `~/.cargo/bin`; ensure that directory is on `PATH`.
Building with `cargo build` or running with `cargo run` updates the checkout's
build artifacts, not an already installed `la`. Reinstall to use new commands
and help text from your shell.

## Run tests and queries

From the repository root, native example tests need no database:

```sh
la test .
```

Database queries require an existing database, supplied by name or position:

```sh
la run --db data.duckdb query.la
la run query.la data.duckdb
la run sqlite query.la data.db
la repl sqlite data.db
```

Use `la --help` for all commands, and `la <command> --help` or `-h` for that
command's existing options. See [example tests](write-example-tests.md) and the
[CLI reference](../reference/cli.md) for discovery and execution behavior.

Tutorial commands use the installed `la` executable. If you are working from a
checkout without installing it, `cargo run -- parse hello.la` is the equivalent
of `la parse hello.la`: everything after `--` is passed to La. Do not paste
`cargo run --` into a REPL submission.
