# Types and schemas

This page describes the type forms accepted by the current La compiler. Types
primarily describe query row shapes and enable static checks before SQL is
emitted. They do not create database tables or install database constraints.
Explicit relation [assertions](operators.md#assertions) validate actual data when
a consuming query executes; they do not change its schema or refine its types.

## Built-in scalar types

| Type | Meaning | DuckDB catalog family |
| --- | --- | --- |
| `Int` | Signed 64-bit integer | Signed integer types up to 64 bits; unsigned types whose entire range fits |
| `Decimal` | Exact fixed-point decimal value | `DECIMAL`, `NUMERIC` only |
| `Float` | Approximate binary64 calculation/value | `FLOAT`/`REAL` inputs widened to `DOUBLE` |
| `Bool` | Boolean | Boolean |
| `String` | Text | Character/text/string |

`Float` is the language spelling; there is no separate La `Real` type.

## Parameter types

External `param` declarations support `Int`, `Decimal`, `Float`, `Bool`, and
`String`, their nullable `?` forms, and transparent aliases of these types.
Records, ADTs, tables, and functions cannot be externally bound. Types are
declared in source, never inferred from supplied values.

A bare `Decimal` parameter has the fixed binding type `DECIMAL(38,18)`; this
does not change the type of existing Decimal literals or table columns. Use
`param amount: Decimal(18,2)` or `Decimal(18,2)?` to choose a narrower contract.
Precision must be 1–38, and scale must be 0–precision. This syntax is specific
to parameter declarations, not general schema/function annotations. Values
must fit exactly: excess integer digits or nonzero fractional digits beyond
the declared scale are rejected before execution, not rounded. Trailing
fractional zeroes may be discarded without loss. Decimal values never pass
through binary floating point. Arithmetic contract checks use the declared
range, not the particular execution's value; a narrower declaration can avoid
an overly broad conservative range.

`Int` bindings must fit signed 64-bit. Float bindings use binary64, including
NaN/infinity. NULL requires a nullable declaration, even though a null literal
is not generally a standalone source value. Ordinary comparison with a NULL
parameter still yields SQL NULL; `x == parameter` does not become `IS NULL`.
Use an explicit `parameter == null` check when needed.

All required bindings are validated before the first query executes. Unused
declarations may be omitted; unknown or duplicate supplied names are errors.

### Binding types and numeric promotion

Text supplied through the CLI or REPL is interpreted according to the declared
parameter type, not inferred using source-literal rules. For a Decimal parameter,
`10`, `10.0`, and `10.00` all supply exactly ten. A decimal point is not required
to establish its type. In La source, however, the literal `10` has type `Int`.

La permits Int-to-Decimal promotion in expressions, including comparison of an
Int parameter with a Decimal column. Backend contract checks still apply: a
comparison requiring an exact common range beyond backend capacity is rejected.
This expression-level promotion does not infer or change the parameter's
declared binding type.

La does not delegate arbitrary binding coercions to DuckDB. A quoted string
such as `"10"` cannot bind a numeric parameter; Float spellings such as `10f`
and exponent notation such as `1e1` cannot bind a Decimal parameter. The native
Rust binding API likewise requires matching value variants: use
`Value::Decimal("10".into())` for Decimal, not `Value::Float(10.0)` or
`Value::String("10".into())`. A native `Value::Int` is an Int binding, not an
implicit Decimal binding.

Precision, scale, and nullability remain strict regardless of spelling:

| Declaration | Accepted examples | Rejected examples |
| --- | --- | --- |
| `Decimal(3,0)` | `999`, `10.000`, `0` | `1000`, `0.001` |
| `Decimal(3,3)` | `0`, `0.999`, `0.1000` | `1`, `0.0001` |
| `Decimal(5,2)` | `10`, `999.99`, `1.23000` | `1000`, `1.001`, `null` |
| `Decimal(5,2)?` | `10`, `999.99`, `1.23000`, `null` | `1000`, `1.001` |

The goal is exact values and explicit type distinctions, not mandatory trailing
zeroes. Extra zeroes never justify rounding a nonzero digit to fit a declaration.

## Record schemas

A record declaration names the columns expected from a table:

```la
type Game = {
    match_uuid: String,
    home_score: Int?,
    away_score: Int?,
    temperature: Float
}

table<Game>("game_meta")
```

Field names are identifiers and are resolved against the database catalog.
Declared schema types are compared with the physical column types during
`compile` and `run`. The schema informs La's compiler; it does not alter the
physical table.

### Nullability

Scalar fields are non-nullable by default. Append `?` to declare a nullable
field: `Int?`, `Decimal?`, `Float?`, `Bool?`, or `String?`.

Nullability propagates through scalar expressions, projections, branches, and
scalar function signatures. Left joins make all right-side output fields nullable;
inner joins preserve input nullability. `count` is non-null, while `sum`, `avg`,
`min`, and `max` are conservatively nullable, even for non-null inputs.

`T` is accepted where `T?` is required, but not the reverse. A branch returning
`T` and another returning `T?` unify to `T?`. Filters do not narrow subsequent
field types. Named `Table<Row>` function parameters and returns check the named
record's field names and types (including nullability); they require the same
set of fields, ignoring relation aliases and field order. Untyped relational
parameters continue to infer structural requirements per call site.
Non-null input declarations remain assumptions about stored data:
catalog checks do not verify `NOT NULL` constraints or scan for missing values.

Use `null` in equality/inequality checks or as an ADT match pattern:

```la
table<Game>("game_meta")
|> filter(.home_score != null and .away_score == null)
```

`x == null` emits `x IS NULL`; `x != null` emits `x IS NOT NULL`. A null literal
has no standalone inferred scalar type and is not a general value that can be
selected, passed to functions, or used in arithmetic.

Null checks work with either operand order and return non-null `Bool`.
Ordinary comparisons such as `x == y` return `Bool?` if either operand is
nullable: comparing two NULL values yields NULL, not true. Boolean operations
use SQL three-valued logic. Filters, join predicates, `if` conditions, and match
guards accept `Bool?`; only true selects a row/branch. False and NULL do not.

Use `coalesce(a, b, ...)` (at least two compatible arguments) to select the first
non-null value. Its result is non-null if any argument is statically non-null:

```la
fn amount_or_zero(amount: Decimal?) -> Decimal = coalesce(amount, 0.0)
```

`coalesce(Int?, Int)` returns `Int`; `coalesce(Int?, Int?)` returns `Int?`.
Numeric arguments follow the promotion rules below. General-purpose `Option<T>`
values are not supported.

## Numeric behavior

- Integer literals are signed 64-bit values, emitted as DuckDB `BIGINT`.
  Unary minus supports `-9223372036854775808`; out-of-range literals fail parsing.
  `Int` always means signed 64-bit, independently of the stored column width.
  Narrower integer inputs are explicitly widened before arithmetic; each integer
  intermediate and output is checked at 64 bits. Catalog integer types whose
  full range does not fit (including DuckDB `UBIGINT`, `HUGEINT`, and `UHUGEINT`)
  are rejected with `E_INTEGER_RANGE`, even if particular stored values fit.
- `1.25` is an exact Decimal literal; `1.25f` and `1f` are approximate Float
  literals emitted as `DOUBLE`. Decimal digits never pass through binary
  floating point. Exponent notation and leading-dot literals are not supported.
  Float inputs stored as binary32 are explicitly widened to binary64 before
  calculations, comparisons, grouping, and aggregation. This does not recover
  precision already lost in the stored binary32 value. Int/Float branch and
  coalesce operands are converted before selection, not after a narrow result
  has already lost precision. Scalar scan/projection results are also canonical
  `BIGINT`/`DOUBLE` values.
- Decimal literals use the precision needed for their digits and their written
  fractional scale. `0.10`, for example, requires `Decimal(2,2)`. Target limits
  are checked before SQL emission, not imposed by the parser. DuckDB supports
  precision up to 38. Catalog Decimal columns retain their declared p/s, and
  the compiler tracks conservative exact ranges through arithmetic and branches.
  An inferred range exceeding target capacity is rejected with a descriptive
  backend-contract diagnostic. This is not proof that every value overflows.
  Unknown bounds remain subject to exact-or-error backend behavior. La does not
  yet expose `Decimal(p, s)` annotations or a rounding-mode option.
- `+`, `-`, and `*` promote `Int` with `Decimal` to `Decimal`, and `Int` with
  `Float` to `Float`. Decimal/Float mixing is rejected, including comparisons
  and branches. Use `to_float(decimal)` explicitly to choose approximate
  arithmetic. `to_float` preserves nullability; large integers may lose precision
  when promoted to Float.
- `/` always returns Float (nullable if either operand is nullable), including
  Decimal division. `avg` converts its argument to binary64 **before** aggregation
  and returns `Float?`; it never computes an integer average and casts afterward.
  `sum`, `min`, and `max` retain the input logical numeric type and are nullable.
  `sum(Int)` uses checked signed-128 accumulation, then checks that the result
  fits signed 64-bit before returning `Int?`. A 64-bit accumulator must not fail
  prematurely on values that later cancel. Signed-128 accumulator overflow also
  raises an error; accumulation is not arbitrary precision. The internal wide
  accumulator is never exposed to subsequent pipeline steps. `sum(Float)` uses
  binary64 inputs/results; `min(Int)` and `max(Int)` return signed-64 results.
  Aggregates ignore NULL inputs;
  all except `count` return NULL on empty/all-null input. `count(expr)` counts
  non-null values; `count()` counts rows.
- Integer and Decimal overflow raise errors rather than wrap. Constant integer
  evaluation and scalar runtime arithmetic are checked at 64 bits. Numeric
  lowering emits ordinary checked SQL operations/casts, not table-value scans
  or runtime input-validation queries. Decimal calculations are fixed-point, not arbitrary
  precision; operations may fail when the required precision/scale exceeds the
  backend's capacity. The selected Float division contract preserves IEEE results:
  nonzero division by zero produces infinity and `0 / 0` produces NaN. These
  are Float values, not NULL. NaN compares equal to NaN and greater than other
  Float values. A backend with different native behavior needs explicit
  contract-preserving lowering; it cannot silently substitute errors or NULLs.

Declaring a floating-point catalog column as `Decimal` is an error. La does not
silently cast approximate stored values into an allegedly exact schema.

Capability profiles and diagnostic codes are described in
[backend semantic contracts](../internal/backend-contracts.md). Only DuckDB
currently has a connector and SQL emitter; reference profiles for other engines
do not imply executable backend support.

## Transparent aliases

An alias names an existing type without creating a distinct runtime or SQL
representation:

```la
type SaleId = Int
type ExternalSaleId = SaleId

type Sale = {
    ID: SaleId,
    EXTERNAL_ID: ExternalSaleId
}
```

Aliases are transparent during checking and lowering. They can refer to a
built-in scalar or declared ADT, and aliases can chain. Cyclic or unresolved
aliases are invalid. Alias declarations do not create SQL domains or casts.

## Algebraic data types

### Enum-only ADTs

```la
type Status = Pending | Paid | Cancelled

type Invoice = {
    ID: Int,
    STATUS: Status
}
```

Enum variants are closed: a match must cover every variant, or end with an
unguarded wildcard arm. Portable tags use textual columns; compatible native
STRUCT tags can also use DuckDB ENUM fields. See the
[storage guide](../how-to/use-native-adts.md).

### Payload ADTs

```la
type Payment =
Card { last4: String }
| BankTransfer { reference: String }

type Receipt = {
    ID: Int,
    PAYMENT: Payment
}
```

Variants may have no payload or a named record payload. Constructors validate
variant and payload field names/types. Matches may bind payload fields, nest,
and use guards. Unguarded arms determine exhaustiveness; guards alone do not
cover a variant. A wildcard arm, when present, must be last.

Table ADTs are normally represented by flattened physical columns. Compatible
DuckDB native `STRUCT` columns may be used automatically; `--native-adts`
requires that representation. See the [storage guide](../how-to/use-native-adts.md).

### ADT value invariants

- A present tag selects exactly one declared variant and is non-null.
- Required active payloads are present; explicitly nullable payloads may be NULL.
- Inactive variant payloads are NULL. Unit variants need only a tag.
- A missing nullable ADT has a NULL tag and all payloads NULL, or a native NULL
  STRUCT. Unknown tags, missing required active payloads, and populated inactive
  payloads are invalid.

Constructors check names and payload types at compilation. Matching stored ADTs
emits SQL-side validity checks when evaluated; it is not a whole-table validation
scan and does not validate unrelated non-null scalar declarations. A null or
wildcard arm does not conceal malformed present ADTs. Physical naming/setup is
documented in the [storage guide](../how-to/use-native-adts.md).

### Matching nullable ADTs

ADT fields and nested ADT payloads may use `?`, including through aliases.
An ADT on the right of a left join also becomes nullable. A match must cover
every declared variant **and null**, either with an unguarded `null` arm or an
unguarded wildcard:

```la
type Payment = Card { last4: String } | Cash
type Invoice = { payment: Payment? }

table<Invoice>("INVOICES")
|> select {
    label = match .payment {
        Card { last4 } -> last4,
        Cash -> "cash",
        null -> "missing"
    }
}
```

`_` covers remaining variants and null. A guarded `null if condition` arm only
matches when its guard is true and does not establish exhaustiveness. Duplicate
unguarded null arms, arms after an unguarded wildcard, and null patterns on
non-null subjects are rejected.

Inside a variant arm, payload binders have their declared types: a required
`String` remains non-null even when the containing ADT is nullable, while an
explicit `String?` or nested `Payment?` remains nullable. Nested nullable ADTs
can be matched with their own null arms. Outside the match, original field
nullability is unchanged. Arm result types unify using the usual branch rules.

A missing flattened ADT has a null tag and **all** payload columns null. Native
storage also accepts a NULL `STRUCT` or an all-null tag/payload layout as missing.
Unknown tags, missing required active payloads, and populated inactive payloads
remain errors, even when the match uses `null` or `_`.

## Function parameter and result types

| Form | Accepted meaning |
| --- | --- |
| `x: Int`, `Decimal`, `Float`, `Bool`, or `String` | Built-in scalar parameter. Add `?` for a nullable parameter. |
| `rows: Table<Row>` | Relation checked against the declared named record `Row`, including field types/nullability. |
| `transform: Function` | Compile-time function/lambda argument, specialized at the call site. Not a runtime SQL value or a parameterized function-signature type. |
| `rows` (no annotation) | Inferred structural input of a relational function; fields are checked per call site. Not a general untyped scalar parameter. |

Scalar return annotations use the built-in scalar names (including nullable
forms), or are inferred if omitted. A relational function with a named
`Table<Row>` input must declare a `Table<Row>` result contract (which can name
a different record type for a projection). Its body must be a pipeline starting
with its first input parameter. An unannotated structural relational input can
retain the inferred output schema without a named result annotation.

```la
type Sale = { id: Int, amount: Decimal }

fn positive(rows: Table<Sale>) -> Table<Sale> =
rows |> filter(.amount > 0)

fn apply(f: Function, x: Int) -> Int = f(x)
fn increment(x: Int) -> Int = x + 1

table<Sale>("SALES")
|> positive
|> select { id = apply(increment, .id) }
```

`Function` arguments can be statically supplied functions, lambdas, or closures.
Specialization checks their concrete uses; they cannot escape as data. There is
no `Function?`, function-valued return annotation, or general generic function
type syntax. Current scalar signature annotations accept built-in scalar types,
not user-defined ADT/alias names; aliases and ADTs remain supported in schema
declarations. Nullable arguments cannot flow into non-null parameters without
handling absence. Recursive return-annotation and compile-time evaluation rules
are described in [function syntax](syntax.md#calls-and-functions).

## Structural typing and inference

Relational functions with untyped row parameters infer the required fields at
each call site:

```la
fn positive_amount(rows) =
rows |> filter(.AMOUNT > 0)

table<Sale>("SALES") |> positive_amount
table<Refund>("REFUNDS") |> positive_amount
```

The compiler checks that each concrete input has referenced fields and retains
its schema through schema-preserving operations. This is per-call structural
row checking, not general polymorphic type inference. Projections produce their
own output schema.

## Limitations

- No general-purpose `Option<T>`, list, tuple, or parameterized user type.
- No distinct nominal semantics for transparent aliases.
- No runtime guarantee that physical data is non-null when a field is declared
  non-nullable; declarations are trusted input contracts.
- No user-defined refinement predicates or generated table constraints.
- Records are accepted as schemas and named select/map/aggregate bodies, not
  general scalar record values. ADT constructors have their own named payload syntax.

Deferred type features and enforcement ideas belong in the
[roadmap](../explanation/roadmap.md), not the current type specification.
