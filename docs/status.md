# La status

La is an early compiler prototype for a typed, functional query language. The
current implementation is **v0.0.1** and targets DuckDB SQL.

## What works today

- Strict source formatting checks, `--` line comments, and `/* ... */` block
  comments.
- Record schemas with `Int`, `Decimal`, `Bool`, and `String` fields.
- Table bindings and relational pipelines.
- Joins, filters, projections, grouping, aggregates, sorting, limits, and
  distinct queries.
- Literals, column references, arithmetic, comparisons, boolean logic, and
  `avg`, `count`, `sum`, `min`, and `max`.
- Name resolution, type/shape validation, SQL generation, DuckDB catalog
  checks, and query execution.
- `parse`, `compile`, and `run`. Generated SQL is written to
  `target/<source-name>.sql` by `compile` and `run`.

## Language specification roadmap

| Construct | Purpose | v0.0.1 status |
| --- | --- | --- |
| `let` | Immutable bindings | **Supported** for relation bindings |
| `fn` | Pure scalar and relational functions | **Partially supported**: scalar/table functions inline, static named-function arguments, and single-parameter row-polymorphic pipelines; no recursion/runtime closures |
| `type` | Algebraic data types | **Partially supported**: records, enum-only ADTs, flattened payload ADTs, and scalar/nested constructors |
| `match` | Pattern matching and branching | **Partially supported**: exhaustive and wildcard matches, guards, nested payloads, constructed/computed subjects, and DuckDB runtime ADT validation |
| `if` | Conditional expressions | **Supported** in scalar expressions; emits SQL `CASE` |
| `do` | Effect sequencing | Planned |
| `|>` | Function application | **Supported** for relational pipeline steps and named relational functions |
| `map` | Row-wise projection | **Supported** as `select`/projection IR sugar |
| Literals | Primitive values | **Supported**: integers, strings, booleans |
| Records | Structured values | **Partially supported**: schemas and select/aggregate bodies |
| Lists | Collections | Planned |

## Important v0 constraints

- A `type` declaration is a database row schema, not yet a general ADT.
- User-defined scalar and relational functions are inlined. Function values
  resolve statically when passed by name; runtime closures/computed functions,
  modules/imports, effects, and recursion are not supported.
- Row-polymorphic functions currently infer concrete schemas per caller and are
  limited to one untyped relational parameter.
- DuckDB is the only backend. Payload ADT table values default to flattened
  columns, and automatically use compatible native `STRUCT` columns when the
  catalog provides them. `--native-adts` makes native layout mandatory.
  Constructor expressions produce DuckDB `STRUCT` values.
- Logical ADT definitions, physical field mappings, portable flattening, and
  a backend schema-optimization hook are implemented. Native DuckDB rewriting
  is still planned.
- ADT design decisions are recorded in [lowering.md](lowering.md): non-null
  tags, required active payloads, inactive payloads null, deterministic
  collision-checked names, and explicit opt-in for native representations.
- Duplicate columns after a join must be qualified (`c.ID`, not `.ID`).
- SQL output prioritizes correctness over optimal query formatting.

## Documentation map

- [Language syntax](syntax.md)
- [Compiler IR](ir.md)
- [La → SQL lowering](lowering.md)
- [CLI commands](commands.md)
- [Project direction](plan.md)
