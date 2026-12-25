# Install the La command

La is an early Rust compiler prototype. There is no packaged release or
prebuilt-download workflow specified here. To install a command from a source
checkout, with Rust/Cargo and the required DuckDB library available, run from
the repository root:

```sh
cargo install --path . --locked
la --version
la --help
```

Ensure Cargo's binary directory is on your executable search path. For dependency
setup, Nix development shells, and bundled/shared-library build choices, see the
[development guide](../internal/development.md).

Tutorial commands use the installed `la` executable. If you are working from a
checkout without installing it, `cargo run -- parse hello.la` is the equivalent
of `la parse hello.la`: everything after `--` is passed to La. Do not paste
`cargo run --` into a REPL submission.
