# Backend semantic contracts

La owns nullability, literal meaning, numeric promotion, and operator precedence.
A target adapter must preserve those rules or reject the query. It must never
silently implement exact Decimal arithmetic with binary Float operations.

This is a compiler/type-metadata boundary, not runtime input validation. DuckDB
remains the default backend; the SQLite adapter
supports a conservative subset. Other native capability profiles are reference
models for adapter development, not executable support or a certificate of
complete dialect equivalence.

## Compiler boundary

The compilation sequence is:

1. Parse, infer types, and lower canonical numeric conversions/checked sums;
   perform backend-independent type/shape checks.
2. Select the physical representation and check catalog compatibility.
3. Collect numeric type metadata and check backend semantic contracts.
4. Emit SQL, then execute only if explicitly requested.

`Backend` implementations declare capabilities and provide their own `emit_sql`.
`Backend::check_contracts` uses the shared checker and optional `NumericCatalog`.
The CLI and REPL run it before emitting any query. `DuckDbBackend::emit_sql`
also checks the catalog and contracts for library callers. The standalone
`sql::emit_sql` is explicitly a DuckDB emitter and checks contracts without
catalog metadata; it is not a generic SQL dialect renderer.

### SQL dialect boundary

`sql::compile_query_with_dialect(plan, &dialect)` is the explicit, connection-free
compilation entry point. `sql::compile_query` and `sql::emit_sql` remain compatible
DuckDB entry points. `DuckDbBackend::compile_query` selects `DuckDbDialect`
explicitly; no CLI behavior or generated DuckDB SQL changes are intended.

Query shaping stays shared in `src/sql.rs`: clause merging, subqueries, joins,
projection, grouping, ordering with NULLs last, and limits. Target rendering lives
behind `SqlDialect` in `src/sql/dialect.rs`. Its hooks cover:

- Target capabilities, checked before rendering each SELECT.
- Parameter casts, numeric literals/conversions, and checked integer sums.
- Function calls (including `to_float`) and embedded NUL character rendering.
- Runtime errors, assertion preflight statements, ADT construction, and field access.

The selected dialect is passed through nested subqueries and assertion extraction,
so preflights and the consuming query use the same target. Parameter collection,
assertion dependency ordering, and value-free manifests remain shared. Dialect
hooks receive rendered SQL fragments, not external parameter values. The current
parameter declarations, validation, and placeholder encoding remain unchanged;
this refactor does not generalize parameter type limits to every future engine.

Every dialect hook is required; a new implementation must preserve La's semantics
or return an error rather than inheriting DuckDB-specific syntax. Capabilities
describe the adapter's implemented behavior, not optimistic native engine support.
Catalog-aware contract checks and transactional preflight execution are still the
responsibility of the backend, not the dialect.

`SqliteDialect` provides conservative SQLite rendering, and `sqlite-backend`
enables the optional bundled `rusqlite` driver. Its `SqliteBackend` checks the
catalog, binds parameters, and executes assertion preflights in the same
transaction as the consuming query. Unsupported numeric contracts are rejected,
not relaxed. See [SQLite backend development](sqlite-backend.md) for supported
operations and the library example. CLI backend selection is positional:
`la run sqlite query.la data.db`, `la compile sqlite query.la data.db`, and
`la repl sqlite data.db`; there is no `--backend` flag or auto-detection.
`BackendKind::open` supplies one persistent connection for a command/session,
and the shared CLI pipeline uses the `Backend` interface at every stage.

`tests/sql_dialects.rs` covers explicit/legacy DuckDB equivalence across example
queries, target-specific contract checks, nested/preflight hook routing, and
propagation of unsupported assertion and ADT runtime-error diagnostics. These
tests also run with `cargo test --no-default-features`.

The shared contract checker never changes the logical plan's types or weakens
Decimal into Float. Canonical numeric lowering makes the existing language
promotion rules explicit with `NumericCast` nodes and encodes integer sums with
`CheckedIntSum`. An adapter can advertise stronger capabilities only after adding
and testing the corresponding SQL lowering. Shared lowering now casts **inputs**
to AVG to binary64, rather than casting an already truncated integer AVG result.
Adapting division also requires preserving the
selected zero-divisor behavior, not just its output type.

## Current language requirements

- Decimal literals retain decimal digits without binary floating-point parsing.
  The parser does not impose DuckDB's 38-digit precision limit on the language.
- Decimal `+`, `-`, and `*` require exact intermediate arithmetic or a capacity
  error, not implicit fractional rounding. Approximation requires explicit
  operand conversions such as `to_float(price) * to_float(quantity)`.
- `/` returns Float and retains the existing infinity/NaN zero-divisor behavior.
  A backend returning NULL or raising an error is not an equivalent lowering.
- `avg` returns `Float?`; integer truncation and a native Decimal result are not
  silently accepted as the implementation of this contract.
- Int is signed 64-bit with checked arithmetic at every scalar intermediate.
  Source catalog types must fit the full signed-64 range; narrow inputs are
  widened explicitly, never left to source-width operators. Float calculations
  use binary64, including widened binary32 sources. Literal meaning, Int/Float
  promotion, nullable casts, and branch/coalesce conversions remain owned by La.
- Integer SUM requires checked signed-128 accumulation and a checked signed-64
  nullable result. Native SUM return families/widths are not inherited. The
  `checked_integer_sum` capability is supplied only by an adapter implementing
  both parts; currently that is DuckDB. Future adapters must implement this
  policy or reject the query with `E_AGGREGATE_SEMANTICS`.
- Float comparison retains the existing behavior that NaN equals NaN and orders
  above other Float values. Native IEEE comparison predicates need adaptation.
- Nullability stays owned by La even when database result metadata is more
  conservative. Arithmetic must not silently introduce NULL on an error path.

These requirements deliberately preserve existing La behavior rather than
change division or NaN semantics while introducing additional adapters.

## Native profiles

Profiles describe limitations before additional lowering is installed:

| Target | Decimal envelope | Relevant native differences |
| --- | --- | --- |
| DuckDB | precision 38, scale 38 | Exact-or-error Decimal arithmetic; Float division and AVG match current La rules. |
| PostgreSQL | unconstrained NUMERIC: 131072 integer digits, 16383 fractional digits | Float division by zero errors; AVG(exact) returns NUMERIC; SUM(BIGINT) returns NUMERIC. The explicit NUMERIC(p,s) declaration limit is a separate 1000-digit limit. |
| SQLite core | no exact Decimal | NUMERIC affinity is not fixed-point arithmetic; integer operations can promote to REAL; division by zero yields NULL; NaN is not preserved as a distinct Float value. |
| MySQL 8.4 | precision 65, scale 30 | Conservative decimal-arithmetic profile pending exact lowering; AVG/SUM on exact inputs return DECIMAL; SELECT division by zero yields NULL. |
| SQL Server | precision 38, scale 38 | Decimal operators can reduce scale; AVG(integer) can truncate; arithmetic error behavior depends on session settings. |
| BigQuery BIGNUMERIC | conservative precision 76, scale 38, at most 38 integer digits | Type parameters do not propagate through expressions; fixed fractional capacity can round; ordinary division errors at zero; AVG(INT64) is Float but AVG(NUMERIC/BIGNUMERIC) is decimal; NaN comparison differs. |
| Snowflake NUMBER | precision 38, scale 37 | Integer names denote NUMBER(38,0); multiplication/division derive and can reduce scale; division by zero errors. |

Profiles with potentially rounding arithmetic conservatively reject Decimal
`+`, `-`, and `*` until a preserving adapter is installed, even for individual
expressions the engine might evaluate exactly. They are not a claim that every
native decimal operation rounds. Extensions such as SQLite decimal support and
Snowflake DECFLOAT require separate, explicitly tested capabilities.

SQL Server's native profile does not assume particular ANSI arithmetic settings.
Session-dependent integer arithmetic is rejected until the adapter guarantees
the necessary settings. No connection/session mutation is added by this change.

`src/numeric.rs` normalizes numeric reads, scalar operations, comparisons,
branches, coalesce, and aggregate arguments without changing logical schemas.
It runs during logical lowering and is idempotent at SQL emission. The DuckDB
emitter maps Int64/Float64 conversions to checked `CAST(... AS BIGINT)` and
`CAST(... AS DOUBLE)`. It implements an integer sum as:

```sql
CAST(SUM(CAST(int64_argument AS HUGEINT)) AS BIGINT)
```

The inner signed-128 accumulation allows cancellation beyond the 64-bit range;
the outer checked conversion prevents the wide result from escaping as La Int.
An empty/all-null sum remains NULL through both conversions. Numeric wildcard
outputs are explicitly projected at canonical width too. Native ADT rewriting
preserves conversions around its rewritten payload paths.
Non-numeric reads carry transparent `TypeAnnotation` metadata, so repeated
numeric lowering also preserves enum/string coalesce and guard types after
native ADT paths replace flattened columns. These annotations do not convert
values or change nullability.

## Precision facts and conservative range checks

Logical `Type::Decimal` remains independent of physical precision/scale.
`NumericCatalog` supplies per-query, per-column `DecimalShape` facts, and the
checker carries them through projections, joins, filters, branches, and inlined
functions. Query indices prevent identical aliases in separate queries from
sharing unrelated type metadata.

For operands with known `(p1,s1)` and `(p2,s2)`, the required exact ranges are:

| Operation | Required precision | Required scale |
| --- | --- | --- |
| Common branch/coalesce/comparison type | max(p1-s1, p2-s2) + max(s1,s2) | max(s1,s2) |
| Addition/subtraction | max(p1-s1, p2-s2) + max(s1,s2) + 1 | max(s1,s2) |
| Multiplication | p1 + p2 | s1 + s2 |

The extra addition digit reserves a carry. These are conservative inferred
ranges, not constant evaluation or proof that every row will overflow. A query
can be rejected even if particular stored values would fit. Narrowing source
column types is appropriate only if their intended value ranges permit it.

DuckDB catalog inspection collects declared p/s for scalar columns and flattened
ADT payloads. Native STRUCT payload types are bound with `DESCRIBE SELECT` on
column paths, without evaluating expressions or scanning rows. Views are treated
as type metadata sources too.

Cardinality-dependent aggregate accumulation bounds cannot generally be proven
at compilation. Integer SUM results are nevertheless bounded by the explicit
checked-64 result conversion; Decimal SUM p/s bounds remain unknown without
additional facts. Bare Decimal declarations also have unknown p/s when no catalog is supplied.
The checker does not fabricate bounds: exact-or-error operations can remain
accepted, while native operators that might silently round are rejected.
Data-dependent overflow and zero divisors are not proven absent by compilation.
The target's checked scalar operations, accumulator, and result casts retain
their specified error behavior; this does not introduce runtime data scans.
No `Decimal(p,s)` surface annotations or general arbitrary-precision evaluator
are introduced here.

## Diagnostics

`ContractDiagnostic` has a stable `ContractCode`, backend, logical query context,
expression, required contract, target limitation, and suggested remediation.
For example:

```text
error[E_DECIMAL_PRECISION]: backend cannot preserve La's contract
  target: DuckDB
  at: query 1, select output `total`
  expression: (t0.price * t0.quantity)
  required: Decimal(42, 6) for the full inferred range
  limitation: maximum decimal precision is 38, with at most 38 integer digits; this is a range limitation, not proof that every value overflows
  help: use narrower source DECIMAL types if their ranges permit, simplify the expression, choose a more capable backend, or explicitly convert operands with to_float(...) if approximation is acceptable
```

Additional codes distinguish unsupported Decimal representation, scale limits,
intermediate rounding, catalog mismatches, division, AVG/SUM, integer behavior,
and Float special-value/comparison behavior. `E_INTEGER_RANGE` explains wider
source types rejected instead of being silently narrowed. CLI errors also identify the source
file. Exact line/column spans are not yet retained through AST/IR inlining;
diagnostics use named outputs/predicates and expressions instead of guessed spans.

Tests cover the native profiles without connecting to unimplemented engines,
plus DuckDB catalog/native-ADT metadata, CLI/REPL gating, and explicit Float
opt-ins. The profile tests are not cross-database execution conformance tests.

## Source references

- [DuckDB numeric types](https://duckdb.org/docs/1.5/sql/data_types/numeric.html)
- [PostgreSQL numeric types](https://www.postgresql.org/docs/current/datatype-numeric.html)
  and [aggregates](https://www.postgresql.org/docs/current/functions-aggregate.html)
- [SQLite types](https://sqlite.org/datatype3.html) and [expressions](https://sqlite.org/lang_expr.html)
- [MySQL Decimal](https://dev.mysql.com/doc/refman/8.4/en/precision-math-decimal-characteristics.html)
  and [arithmetic](https://dev.mysql.com/doc/refman/8.4/en/arithmetic-functions.html)
- [SQL Server precision/scale](https://learn.microsoft.com/en-us/sql/t-sql/data-types/precision-scale-and-length-transact-sql)
  and [AVG](https://learn.microsoft.com/en-us/sql/t-sql/functions/avg-transact-sql)
- [BigQuery types](https://cloud.google.com/bigquery/docs/reference/standard-sql/data-types)
- [Snowflake numeric types](https://docs.snowflake.com/en/sql-reference/data-types-numeric)
  and [arithmetic](https://docs.snowflake.com/en/sql-reference/operators-arithmetic)
