# Type system and nullability

La's type system exists to catch mistakes before SQL is emitted. Types describe
query row shapes and enable static checks; they do not create database tables or
install database constraints.

## What types describe

A La type describes the shape of rows flowing through a pipeline — the columns
La expects a table or expression to produce. The compiler compares declared
schema types with the physical column types in DuckDB's catalog during
`compile` and `run`. A mismatch is reported before any SQL is executed.

Types are a compile-time contract between your La source and the database
catalog, not a runtime assertion about the data already sitting in the table.
A declared non-nullable input field is a trusted assumption about stored data,
not a runtime guarantee: catalog checks do not enforce physical `NOT NULL`
constraints. In contrast, NULLs introduced by query operations such as outer
joins and aggregates are reflected in La's inferred output types.

## Scalar types

| Type | Meaning | Notes |
| --- | --- | --- |
| `Int` | Integer | DuckDB integer family |
| `Decimal` | Exact fixed-point decimal | `DECIMAL`, `NUMERIC` only |
| `Float` | Approximate floating-point | `FLOAT`, `REAL`, or `DOUBLE` |
| `Bool` | Boolean | Boolean |
| `String` | Text | Character/text/string |

`Float` is the language spelling; there is no separate La `Real` type.

## Nullability

Scalar fields are non-nullable by default. Append `?` to declare a nullable
field: `Int?`, `Decimal?`, `Float?`, `Bool?`, or `String?`.

Use `null` in equality/inequality checks or as a nullable ADT match pattern:

```la
filter(.home_score != null and .away_score == null)
```

`x == null` lowers to `x IS NULL`; `x != null` lowers to `x IS NOT NULL`. A
null literal has no standalone inferred scalar type and is not a general value
that can be selected, passed to functions, or used in arithmetic.

### Propagation and missing-value handling

Nullable types propagate through arithmetic, ordinary comparisons, Boolean
operations, projections, scalar function signatures, and branch result types.
Left joins make right-side output fields nullable. Aggregates other than `count`
are conservatively nullable, including on non-null input. Filters do not narrow
subsequent field types.

`x == null` is a non-null Boolean test, unlike `x == y`: ordinary comparison
with a missing operand yields NULL. SQL three-valued logic applies, and only true
selects a row or conditional branch. Use `coalesce(value, fallback)` to turn a
nullable value into a non-null one when the fallback is non-null. A nullable
argument cannot silently flow into a non-null function parameter.

This is scalar SQL nullability, not a general-purpose `Option<T>` type system.
For the full contract and numeric rules, see [types](../reference/types.md).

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

Field names are identifiers resolved against the database catalog. The schema
informs La's compiler; it does not alter the physical table.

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

## Algebraic data types (ADTs)

### Enum-only ADTs

```la
type Status = Pending | Paid | Cancelled

type Invoice = {
    ID: Int,
    STATUS: Status
}
```

Enum variants are closed: a `match` must cover every variant, or end with an
unguarded wildcard arm.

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
makes native layout mandatory. See [Use native ADTs](../how-to/use-native-adts.md).

### ADT value invariants

These rules apply to La values independently of their physical representation:

- A present ADT discriminator/tag is **non-null** and selects exactly one
  declared variant. A nullable ADT may instead be missing: its tag and all
  payload columns are null (or its native `STRUCT` is NULL).
- A payload field belonging to the selected variant is **non-null** when its
  La type is non-nullable.
- Payload fields belonging to inactive variants are **null** in the portable
  flattened representation.
- Unit variants have only a tag and no payload columns.

A row with an unknown tag, missing required active payload, or populated
inactive payload is invalid. La rejects such values at construction or validates
them at a database boundary; SQL `NULL` behavior must not make invalid states
appear valid.

Matches on nullable ADTs cover null with `null -> ...` or an unguarded wildcard.
Variant binders regain the payload's declared type within that arm, so required
fields remain non-null without erasing explicitly nullable nested values. A null
or wildcard arm does not suppress validation of malformed present values.

## Structural typing and inference

Relational functions with untyped row parameters infer the required fields at
each call site:

```la
fn positive_amount(rows) =
    rows |> filter(.AMOUNT > 0)

table<Sale>("SALES") |> positive_amount
table<Refund>("REFUNDS") |> positive_amount
```

The compiler checks that each concrete input has the referenced fields and
retains its schema through schema-preserving operations. This is per-call
structural row checking, not general polymorphic type inference. Projections
produce their own output schema.

## Limitations

- No general-purpose `Option<T>`, list, tuple, or parameterized user type.
- No distinct nominal semantics for transparent aliases.
- No general runtime validation of non-null scalar input declarations.
- No user-defined refinement predicates or generated table constraints.
- Records primarily describe table rows and projection results; arbitrary
  first-class record values are limited.

## Where type constraints fit

La currently has **no refinement/domain predicate syntax**. For example, this
is not valid La:

```text
type RoundScore = Int where value <= 10
```

The intended direction is to express a domain predicate using ordinary La query
expressions rather than inventing a separate SQL-only constraint language. Since
La compiles queries rather than DDL, declaring a type does not add a `CHECK`
constraint to an existing table. See the
[roadmap](../internal/plan.md#type-constraints-and-sql-enforcement-roadmap).

For a reference listing of type forms, see
[Types and schemas](../reference/types.md). For the current feature boundary,
see [Feature status](../internal/status.md).
