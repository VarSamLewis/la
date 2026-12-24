# La status

La is an early compiler prototype for a typed, functional query language. The
current implementation is **v0.0.1** and targets DuckDB SQL.

## What works today

- Explicit `la fmt` / `la fmt --check`, independent of source validity;
  `--`/`//` line comments and non-nested `/* ... */` block comments.
- Double-quoted strings with quote/backslash, newline/carriage-return/tab, and
  Unicode scalar escapes; case-sensitive La names and case-insensitive SQL
  output collision checks. Projections require named outputs, while operator
  aliases remain supported without warnings.
- Record schemas with `Int`, `Decimal`, `Float`, `Bool`, and `String` fields;
  scalar nullability annotations use `?` and `null` equality checks lower to
  SQL `IS NULL` / `IS NOT NULL`.
- Table bindings and relational pipelines.
- Joins, filters, projections, grouping, aggregates, sorting, limits, and
  distinct queries.
- Literals, column references, arithmetic, comparisons, boolean logic, and
  `avg`, `count`, `sum`, `min`, `max`, `coalesce`, and `to_float`.
- Name resolution, type/shape validation, SQL generation, DuckDB catalog
  checks, and query execution.
- Compiler-side backend capability checks, conservative Decimal range tracking
  from literals/catalog metadata, and structured semantic-contract diagnostics.
  Non-DuckDB profiles are reference models only, not additional connectors.
- Canonical signed-64 Int arithmetic/results, binary64 Float calculations,
  explicit pre-aggregate AVG conversion, and checked integer sums with signed-128
  accumulation and signed-64 nullable results.
- `parse`, `compile`, and `run`. Generated SQL is written to
  `target/<source-name>.sql` by `compile` and `run`.
- `repl`: multiline semicolon-terminated submissions, editable session history,
  persistent declarations and DuckDB connection, and recoverable errors.

Scalar nullability propagates through joins, aggregates, expressions, branches,
and scalar function signatures. Input declarations are trusted; La does not
validate stored non-null scalar values or create DDL constraints. Nullable ADTs
support exhaustive null/wildcard matching, nested payloads, and variant-local
payload type refinement. See the [type reference](../reference/types.md).

## Language specification roadmap

| Construct | Purpose | v0.0.1 status |
| --- | --- | --- |
| `let` | Immutable bindings | **Supported** for relation bindings |
| `fn` | Pure scalar and relational functions | **Partially supported**: scalar/table functions inline, static higher-order calls and closures, compile-time constant recursion, and structural row constraints per call site |
| `type` | Algebraic data types | **Partially supported**: records, transparent aliases, enum-only ADTs, flattened payload ADTs, and scalar/nested constructors |
| `match` | Pattern matching and branching | **Partially supported**: exhaustive and wildcard matches, guards, nested payloads, constructed/computed subjects, and DuckDB runtime ADT validation |
| `if` | Conditional expressions | **Supported** in scalar expressions; emits SQL `CASE` |
| `do` | Effect sequencing | Planned |
| `|>` | Function application | **Supported** for relational pipeline steps and named relational functions |
| `map` | Row-wise projection | **Supported** as `select`/projection IR sugar |
| Literals | Primitive values | **Supported**: integers, exact decimals, Float literals with `f` suffix, strings, booleans, null checks |
| Records | Structured values | **Partially supported**: schemas and select/aggregate bodies |
| Lists | Collections | Planned |

## Important v0 constraints

- A `type` declaration is a database row schema, not yet a general ADT.
- User-defined scalar and relational functions are inlined. Function-valued
  expressions are specialized at call sites; they cannot escape as runtime SQL
  values. Recursion is compile-time only and requires constant arguments.
- Row-polymorphic functions infer concrete structural constraints per caller;
  row-data-dependent recursive evaluation is not supported without backend
  recursive-query/UDF semantics.
- DuckDB is the only backend. Payload ADT table values default to flattened
  columns, and automatically use compatible native `STRUCT` columns when the
  catalog provides them. `--native-adts` makes native layout mandatory.
  Constructor expressions produce DuckDB `STRUCT` values.
- Logical ADT definitions, physical field mappings, portable flattening, and
  a backend schema-optimization hook are implemented. Native DuckDB rewriting
  is still planned.
- ADT design decisions are recorded in [lowering](lowering.md): non-null
  tags, required active payloads, inactive payloads null, deterministic
  collision-checked names, and explicit opt-in for native representations.
- Duplicate columns after a join must be qualified (`c.ID`, not `.ID`).
- SQL output prioritizes correctness over optimal query formatting.

## Documentation map

- [Language syntax](../reference/syntax.md)
- [Types and schemas](../reference/types.md)
- [Relational operators](../reference/operators.md)
- [Compiler IR](ir.md)
- [La → SQL lowering](lowering.md)
- [CLI commands](../reference/cli.md)
- [Project direction](plan.md)
