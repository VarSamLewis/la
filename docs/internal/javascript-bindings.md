# JavaScript binding development

## Layout and architecture

- `bindings/node/src/lib.rs`: napi-rs adapter, per-connection Rust worker threads,
  and async task replies.
- `bindings/node/index.js`: JavaScript API, exact parameter markers, error
  classes, and object-row conversion.
- `bindings/node/index.mjs`: ESM exports.
- `bindings/node/index.d.ts`: shared JavaScript/TypeScript API declarations.
- `bindings/node/scripts/build.cjs`: Cargo build and addon artifact copy.
- `bindings/node/tests/`: Node integration tests and compile-time TypeScript tests.

The adapter calls `src/execution.rs`; it does not reimplement La compilation or
execute SQL through a separate JavaScript driver. The Rust backend itself is
never required to be `Send` or `Sync`: a dedicated thread opens and owns it.
Only owned query strings, validated values, results, and channel handles cross
threads. No C ABI or changes to the Python binding are required.

Commands are enqueued before scheduling napi-rs async work, preserving invocation
order regardless of libuv scheduling. Closing atomically removes the sender and
queues a close command after accepted queries. The worker drops its backend
before acknowledging closure. Channel disconnection also releases the backend
on its owning thread. Napi methods share a mutex-protected sender so pending
async calls do not prevent a concurrent close request through mutable-borrow
restrictions on the native class.

## Build

For a quick SQLite-only build, from the repository root with Node.js 22+, npm,
Rust/Cargo, and a C toolchain:

```sh
npm --prefix bindings/node install
npm --prefix bindings/node run build:sqlite
node examples/javascript_bindings.mjs
node examples/typescript_bindings.ts
```

The JavaScript, TypeScript, and Python binding examples all query the existing
`examples/v0.sqlite` produced by `examples/setup_example_dbs.py --sqlite-only`.
They do not recreate it. The Node examples choose `backend: 'sqlite'` explicitly
and use Float for the sample database's approximate REAL amounts.
They filter on Int sale IDs, print an identical table, and perform a second
parameterized query for sale ID 10. The Node binding uses `9n`/`10n` for these
Int parameters; Python uses `9`/`10`. See [run the binding examples](binding-examples.md)
for optional database setup and the shared expected output.

The TypeScript command above requires Node 24 or Node 22.18+ with native type
stripping. For older supported Node versions, run the JavaScript file instead.

For both engines, use `npm --prefix bindings/node run build`. That default
release build bundles both SQLite and DuckDB. It compiles DuckDB's
C++ source tree and may take several minutes with substantial RAM usage. Set
`CARGO_BUILD_JOBS=2` to limit compiler parallelism on smaller machines. Bundling
the engines does not eliminate operating-system C/C++ runtime dependencies.

`build:sqlite`, `build:dev`, and `build` all replace `bindings/node/la.node`.
`availableBackends` reflects the currently installed binary, not every backend
supported by the source. A SQLite-only build still requires an explicit
`backend: 'sqlite'` option because the Node API default remains DuckDB.

If Cargo reports that it is waiting for a build-directory lock, another build
owns the shared target directory. Let it finish or cancel that active build
before switching build modes; do not remove lock files to bypass it. See
[build-lock troubleshooting](binding-examples.md#a-build-waits-for-a-file-lock).

For faster development using the repository's shared-library DuckDB mode:

```sh
npm --prefix bindings/node run build:dev
```

This includes both engines but requires DuckDB's shared library and C++ runtime
to be discoverable by the dynamic loader. Use the repository's development shell
for its runtime configuration. Do not distribute this development addon assuming
that other machines already have its native dependencies.

The build script finds the actual Cargo `cdylib` artifact from JSON messages,
including custom target directories, and copies it to `bindings/node/la.node`.
No global napi CLI or JavaScript runtime dependency is required.

The root remains the workspace's default member. Ordinary `cargo test` does not
build either language binding. Use `cargo check -p la-node` to check its default
bundled configuration, or the shared-library configuration explicitly:

```sh
cargo check -p la-node --no-default-features --features sqlite-backend,duckdb-system
cargo clippy -p la-node --no-default-features --features sqlite-backend,duckdb-system --no-deps
cargo fmt --all -- --check
```

## Tests and examples

```sh
npm --prefix bindings/node test
npm --prefix bindings/node run test:types
node examples/javascript_bindings.mjs
node examples/typescript_bindings.ts
cargo test
```

The TypeScript example uses Node's native type stripping (Node 24 or 22.18+),
not a separate transpiler. Integration tests use Node's built-in `node:sqlite`
(Node 22.13+ recommended) to populate temporary SQLite databases and copy
`examples/v0.duckdb` for DuckDB tests. They do not overwrite the existing example
database. SQLite-only builds skip DuckDB tests; full builds exercise both.

Tests cover row types and metadata, full signed-64-bit integers, exact
38-digit decimals, parameter injection resistance, source/parameter errors,
assertion preflights and recovery, multiple connections, pending-query close,
safe special object keys, ESM/CommonJS imports, and Node worker-thread loading.
The TypeScript checks cover both module formats and rejected API misuse.

## Packaging

This package is private/local for now. Build it before importing it or linking
it into another project. `npm install` installs development tools; it deliberately
does not silently start a large DuckDB source build.

After a successful native build:

```sh
npm pack ./bindings/node --dry-run
```

The package includes the wrappers, declarations, README, and `la.node`, not the
Rust sources or `node_modules`. The binary is specific to the build platform and
architecture. N-API avoids a separate rebuild per compatible Node ABI version,
but it does not make binaries portable between operating systems, architectures,
or incompatible system runtimes. Published per-platform binaries, automatic
installation, signing, and cross-platform CI are deferred. A generic package
must not be published with a single developer-machine binary.
