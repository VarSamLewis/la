# La overview and scope

La is a statically checked, functional **query language**. It provides composable
relational pipelines, trustworthy query types, and actionable diagnostics, while
delegating execution and optimization to the database. DuckDB is the default
backend; `run`, `compile`, and `repl` also accept a positional `sqlite` selector.
The [SQLite adapter](../internal/sqlite-backend.md) supports a conservative subset;
numeric parity remains future work. The current prototype version is **v0.0.1**.

La is query-only today: it reads existing tables and computes results. Declaring
a type does not create storage, modify rows, install constraints, or validate all
stored data. Database setup and migrations remain external.

## Supported features

"Supported" means the feature exists within the boundaries below, not that La
implements every operation a database offers. The linked references specify the
exact accepted forms. Future work is listed separately in the [roadmap](roadmap.md).

| Area | Supported today | Boundary |
| --- | --- | --- |
| Table sources | Declared record schemas and `table<Row>("name")` | Tables must already exist; declarations are not DDL. |
| Query composition | Immutable relation bindings and `\|>` pipelines | Bindings describe deferred queries, not materialized tables. |
| Filtering | `filter`, with `where` and `having` aliases | Only true retains a row; false and NULL are discarded. |
| Data assertions | `assert(predicate, "message")` validates all rows at its pipeline position before a consuming query executes | True passes; false and NULL fail. Separate transactional SQL checks; no type refinement, installed constraints, or automatic validation of schemas. |
| Projection | Named `select { name = expression }` and row-lambda `map` | Omitted fields are dropped; positional projections are rejected. `project` remains an alias. |
| Joins | Inner/left joins, qualified aliases, and transformed inputs on either side | Rebinding a derived input requires unique output names; left joins make right-side outputs nullable. |
| Aggregation | Grouping and `count`, `sum`, `avg`, `min`, `max` | Aggregates other than `count` are conservatively nullable. |
| Ordering and selection | `order_by`, `limit`, and `distinct` | NULLs sort last. Filters/projections/limits preserve order; joins/aggregates/distinct clear it. Ties are unspecified. |
| Scalar types | `Int`, `Decimal`, `Float`, `Bool`, and `String` | Dates/timestamps and collections are not implemented. |
| Query parameters | Typed `param` declarations with separate CLI/REPL values and DuckDB driver binding | Built-in scalars and nullable variants only; identifiers, SQL fragments, composite values, and parameterized limits are not supported. |
| Nullability | `?`, null checks, three-valued comparisons/logic, and `coalesce` | Input declarations are trusted; filters do not refine subsequent column types. |
| Numeric semantics | Checked Int64 scalar arithmetic, binary64 calculations, exact Decimal rules, explicit numeric promotion | Integer sums use checked signed-128 accumulation and a checked Int64 result; AVG converts inputs before aggregation. |
| Expressions | Arithmetic, comparisons, Boolean logic, unary operators, and `if` | Comparisons cannot be chained. Operator precedence is language-defined. |
| Strings | Double-quoted literals, Unicode, and documented escapes | Literal support is not a general string-operation library. |
| Domain shapes | Record schemas, transparent aliases, enum/payload ADTs, and constructors | Transparent aliases do not provide nominal type identity; general refinements are not implemented. |
| Pattern matching | Exhaustive ADT matches, nullable subjects, guards, wildcards, and nested payloads | Guards do not establish exhaustiveness; malformed stored ADTs are checked when matching. |
| Scalar/relational functions | Compile-time expansion, named table contracts, structural row requirements, static higher-order calls, and closures | Function values cannot escape into runtime data; row polymorphism is not a general explicit-generics system. |
| Recursion | Compile-time evaluation with constant arguments | Row-dependent recursion is not supported. |
| Physical ADT storage | Portable flattened columns and compatible DuckDB STRUCT layouts | Native storage is a backend optimization, not a different logical type system. |
| Backend checks | Catalog compatibility and semantic capability checks with descriptive errors | Reference profiles for other databases are not connectors or claims of full support. |
| Tooling | Backend-independent parse/check, explicit formatting/check mode, SQL compilation, execution, a stateful REPL, and global/per-command help | REPL declaration rollback is not a database transaction. |
| Example tests | Named `test` blocks, local bindings, Boolean `expect` checks, and recursive `.la` discovery through `la test <path>` | All tests run in independent file scopes. Evaluator supports Int, Bool, and String scalar functions, not database access, division, relation fixtures, or property generation. |
| Names and aliases | Case-sensitive La names; canonical operator spellings with accepted aliases | SQL-visible output names and join aliases must not collide ignoring SQL identifier case. |

For details, see [syntax](../reference/syntax.md), [types](../reference/types.md),
[operators](../reference/operators.md), and [CLI behavior](../reference/cli.md).

## Intentional boundaries

- **No production La runtime for executing query logic.** Functions and lambdas specialize
  at compile time; SQL executes in DuckDB. Runtime function values are out of
  scope for now. This does not remove database execution or existing SQL-side
  overflow and ADT checks. A bounded scalar evaluator is available for native
  example tests and compiler constant evaluation, not production query execution.
- **Query-only scope.** CRUD writes, schema creation, DDL, and migrations are
  future design topics, not prerequisites for a useful query language.
- **No automatic stored-data validation.** Scalar input declarations are trusted.
  Catalog checks inspect metadata, not table contents. Explicit `assert` operators
  request validation scans; schema declarations alone do not. General automatic
  boundary validation remains deferred; existing SQL error behavior and
  match-time ADT checks remain in place.
- **Semantic portability, not just SQL rendering.** If a target adapter cannot
  preserve required NULL, ordering, arithmetic, or error semantics, La must reject
  the query and explain the unsupported contract. Silent approximation or a
  backend-specific semantic relaxation is not the default.

The [roadmap](roadmap.md) separates near-term priorities, deferred limitations,
and work outside the current scope. Implemented scalar example tests and data
assertions, and future property-based tests, are described in
[Testing direction](testing.md). The roadmap does not promise dates or new syntax.

## How compilation works

1. **Parse and check:** resolve declarations, columns, and function calls; infer
   query types and lower the source into a typed relational plan (IR). Functions
   and lambdas expand into that plan rather than becoming database UDFs.
2. **Check the target:** for compilation/execution, compare declared schemas with
   the database catalog and verify that the adapter can preserve La's semantic
   contracts. Unsupported exactness, numeric ranges, or operation behavior cause
   a diagnostic, not a silent switch to approximate values.
3. **Emit SQL:** shape the plan into queries and subqueries with explicit
   conversions, checked sums, and ordering where required. Assertions add
   standalone validation preflights before the result SELECT.
4. **Execute when requested:** `compile` emits SQL; `run` and REPL queries also
   execute it in DuckDB. Merely defining a relation binding does not run it.

`la test` shares the parser and checker but follows a different execution path:
it evaluates concrete scalar examples without emitting or executing SQL. Directory
discovery is runner-side filesystem traversal, not a new language capability.

The [CLI reference](../reference/cli.md) describes stages and outputs. For
compiler internals, see [IR](../internal/ir.md), [physical lowering](../internal/lowering.md),
and [backend contracts](../internal/backend-contracts.md). Compiler/storage terms
are defined in the [glossary](../reference/syntax.md#glossary).
