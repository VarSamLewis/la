# La reference

This reference documents the language and command-line behavior implemented by
the current compiler. La is a statically checked query language that compiles
relational pipelines to SQL; it does not have a general-purpose runtime.

## Language reference

- [Syntax and semantics](syntax.md): declarations, types, expressions,
  pipelines, SQL lowering, and current limitations.
- [Type system](types.md): scalar types, schemas, aliases, ADTs, nullability,
  inference, and planned domain predicates.
- [Relational operators](operators.md): joins, filtering, projection,
  grouping, aggregation, sorting, and limits.

## Tooling

- [CLI reference](cli.md): parsing, compiling, running, options, outputs, and
  failure behavior.

## Scope and status

The implemented backend is DuckDB. `parse` checks a source file without a
database; `compile` and `run` consult a DuckDB catalog. La emits queries, not
table-creation or migration DDL. In particular, a La schema declaration does
not install database constraints or validate all existing rows.

See [feature status](../internal/status.md) for a compact implementation
overview, [lowering notes](../internal/lowering.md) for physical ADT mappings,
and [the language plan](../internal/plan.md) for future direction.
