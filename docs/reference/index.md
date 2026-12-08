# La language and CLI reference

This is an entry point to the current v0 reference material, rather than a
separate exhaustive specification.

## Language

- [Surface syntax](syntax.md) — declarations, expressions, pipelines, and
  runnable examples.
- [Feature status](../internal/status.md) — implemented and deferred language constructs.

## Compiler and command line

- [CLI commands](commands.md) — `parse`, `compile`, and `run`, flags, and build
  profiles.
- [Relational IR](../internal/ir.md) — the compiler's relational intermediate
  representation.
- [Lowering](../internal/lowering.md) — schema and physical representation decisions.

La's current validation target is DuckDB. `la parse` checks a source file
without a database; `compile` and `run` also use a DuckDB database for catalog
checks. Generated SQL is written under `target/`.
