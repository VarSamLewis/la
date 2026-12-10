# Types and schemas

This page describes the type forms accepted by the current La compiler. Types
primarily describe query row shapes and enable static checks before SQL is
emitted. They do not create database tables or install database constraints.

## Built-in scalar types

| Type | Meaning | DuckDB catalog family |
| --- | --- | --- |
| `Int` | Integer | Integer types |
| `Decimal` | Exact/SQL numeric value | `DECIMAL`, `NUMERIC`, and compatible numeric families |
| `Float` | Approximate floating-point value | `FLOAT`, `REAL`, or `DOUBLE` |
| `Bool` | Boolean | Boolean |
| `String` | Text | Character/text/string |

`Float` is the language spelling; there is no separate La `Real` type.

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

The current nullable support is intended for schema fields and null checks. It
is not a complete option type system: nullability is not generally propagated
through arbitrary expressions, function signatures, or every operator. SQL
itself may produce NULL according to its normal semantics (for example from an
outer join or aggregate), independently of La's declared input schema.

Use `null` only in equality/inequality checks:

```la
table<Game>("game_meta")
|> filter(.home_score != null and .away_score == null)
```

`x == null` emits `x IS NULL`; `x != null` emits `x IS NOT NULL`. A null literal
has no standalone inferred scalar type and is not a general value that can be
selected, passed to functions, or used in arithmetic.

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
unguarded wildcard arm. DuckDB stores enum values using supported textual or
enum-like representations as described in [lowering](../internal/lowering.md).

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
requires that representation. See [physical lowering](../internal/lowering.md).

## Type constraints and business rules

The current compiler has **no refinement/domain predicate syntax**. For
example, this is not currently valid La:

```text
type RoundScore = Int where value <= 10
```

The design direction is to express a domain predicate with the same La
expression/query language used elsewhere, rather than inventing a separate
SQL-only constraint language. For example, a future type could state that a
round score is at most 10 and compile that predicate to SQL where supported.
This is a roadmap item, not implemented behavior. Since La currently compiles
queries rather than DDL, declaring a type does not add a `CHECK` constraint to
an existing table. See [the plan](../internal/plan.md#type-constraints-and-sql-enforcement-roadmap).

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
- No full nullability propagation or static guarantee that physical data is
  non-null when a field is declared non-nullable.
- No user-defined refinement predicates or generated table constraints.
- Records primarily describe table rows and projection results; arbitrary
  first-class record values are limited.
