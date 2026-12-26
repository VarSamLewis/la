# La → SQL lowering

This document defines how La constructs map to relational SQL. It is the
contract between La's backend-independent typed IR and a database backend.

The compiler currently implements the rows marked **Implemented** for DuckDB. Rows marked
**proposed** describe the intended direction and are not language features yet.

The IR now has backend-independent ADT definitions and physical-field mapping
types. `src/physical.rs` implements portable recursive flattening. DuckDB's
`--native-adts` option rewrites compatible flattened plan references to nested
field paths under a native `STRUCT` column. The portable form is flattened;
ordinary execution may select a compatible native catalog layout automatically.

## Design rules

1. **La semantics come first.** A program has the same meaning regardless of
   backend; a backend chooses the best faithful representation.
2. **Prefer portable relational SQL.** Backend-specific features are
   optimizations, not required language semantics.
3. **Keep physical representation explicit.** The catalog checker verifies how a
   declared La type maps to one or more database columns.
4. **Lower after type checking.** SQL generation consumes resolved typed IR,
   never source syntax directly.
5. **Physical representation is explicit at the catalog boundary.** The
   portable form is the default; DuckDB may use a matching native schema when
   catalog inspection confirms that representation is available.

## Scalar types

| La type | Portable SQL representation | DuckDB representation | Status |
| --- | --- | --- | --- |
| `Int` | integer | `BIGINT`/integer family | Implemented |
| `Decimal` | exact decimal | Exact `DECIMAL`/`NUMERIC` catalog columns only; floating-point storage is rejected | Implemented |
| `Float` | binary64 | `FLOAT`/`REAL` widened to `DOUBLE`, or `DOUBLE` | Implemented |
| `Bool` | boolean | `BOOLEAN` | Implemented |
| `String` | variable-length text | `VARCHAR` | Implemented |
| `T?` | nullable representation of `T` | nullable scalar or ADT representation | Implemented |
| `Option<T>` | nullable representation of `T` | nullable `T` | Proposed |

## Relations and pipeline operations

| La construct | SQL lowering | Status |
| --- | --- | --- |
| `table<T>("NAME")` | `FROM NAME AS alias` | Implemented |
| `filter(pred)` / `where(pred)` | `WHERE pred` | Implemented |
| `assert(pred, "message")` | Separate EXISTS/CASE/error preflight before the result query, in one transaction | Implemented; false and NULL fail, no schema refinement |
| `left_join(right, (l, r) -> pred)` | `LEFT JOIN right ON pred` | Implemented |
| `inner_join(right, (l, r) -> pred)` | `INNER JOIN right ON pred` | Implemented |
| `select { name = expression }` / `project { ... }` | `SELECT expression AS name` | Implemented; named outputs required |
| `group_by(keys)` + `aggregate { ... }` | `SELECT keys, aggregates ... GROUP BY keys` | Implemented |
| `filter` after aggregation | `HAVING` or a subquery `WHERE` | Implemented |
| `order_by(...)` / `sort(...)` | `ORDER BY` | Implemented |
| `limit(n)` | `LIMIT n` | Implemented |
| `distinct` | `SELECT DISTINCT` | Implemented |

The SQL generator may introduce a subquery where directly merging clauses
would change query semantics.

## Scalar expressions

| La expression | SQL lowering | Status |
| --- | --- | --- |
| `.COLUMN` | resolved `alias.COLUMN` | Implemented |
| `alias.COLUMN` | `alias.COLUMN` | Implemented |
| integer, exact decimal, Float, string, boolean literals | Typed SQL literal/cast with backend escaping | Implemented |
| `param name: Type` used in an expression | Typed driver-bound placeholder with a value-free manifest | Implemented for built-in scalars and nullable variants |
| `==`, `!=`, `<`, `<=`, `>`, `>=` | comparison operator | Implemented |
| `and`, `or`, `not` | `AND`, `OR`, `NOT` | Implemented |
| `+`, `-`, `*`, `/` | arithmetic operator | Implemented |
| `avg`, `count`, `sum`, `min`, `max` | corresponding SQL aggregate | Implemented |
| `if condition then a else b` | `CASE WHEN condition THEN a ELSE b END` | Implemented |

## Records, ADTs, and collections

Rows marked proposed establish intended representations before those
constructs are supported. Flattened payload-ADT schemas are implemented.

| La construct | Portable SQL representation | DuckDB optimization | Status |
| --- | --- | --- | --- |
| Record field in a table schema | one column per field | same | Record schemas implemented |
| Record value | flattened columns or a backend record value | `STRUCT` | Proposed |
| `Option<T>` | nullable column/value | nullable `T` | Proposed |
| Enum ADT: `type Status = Pending | Completed` | string/discriminator column | `VARCHAR` (current) or `ENUM` (future optimization) | Implemented |
| Payload ADT | discriminator plus nullable payload columns | Compatible `STRUCT` table columns | Implemented: flattened layouts, scalar constructors, and native table optimization; no UNION mapping is implemented |
| `match` over an enum | `CASE` on discriminator | same | Implemented for exhaustive and nested payload matches |
| `List<T>` | child relation or encoded collection, depending on operation | `LIST<T>` | Proposed |

### ADT representation example

```la
type Payment =
    Card { last4: String }
    | BankTransfer { reference: String }
```

The canonical portable flattened representation is:

```sql
PAYMENT_TAG                       VARCHAR NOT NULL,
PAYMENT_CARD_LAST4                VARCHAR NULL,
PAYMENT_BANK_TRANSFER_REFERENCE   VARCHAR NULL
```

For a logical `PAYMENT` field, `Card { last4 = "1234" }` lowers to a `PAYMENT_TAG`
of `Card` and a `PAYMENT_CARD_LAST4` value. Matching lowers to `CASE` expressions
over the tag. Constructors populate only the selected variant's payload;
match-time checks reject malformed stored values when evaluated. Schema
declarations do not trigger whole-table validation scans.

### Nullability and value invariants

These rules apply to La values independently of their physical representation:

- A present ADT discriminator/tag is **non-null** and selects exactly one
  declared variant. For a nullable ADT, absence is represented by a null tag
  and all payload columns null (or a NULL native `STRUCT`).
- A payload field belonging to the selected variant is **non-null** when its
  La type is non-nullable. Explicit `T?` payload fields may be null.
- Payload fields belonging to inactive variants are **null** in the portable
  flattened representation.
- Unit variants have only a tag and no payload columns.
- A row with an unknown tag, missing required active payload, or populated
  inactive payload is invalid. La must reject such values at construction or
  validate them at a database boundary; SQL `NULL` behavior must not make these
  invalid states appear to be valid variants.

The current language has no general `Option<T>`, but supports nullable scalar
and ADT fields using `?`. Physical SQL columns may also need to be nullable to
represent inactive variants or an outer join; the tag/payload invariant is
stronger than column-level SQL nullability.

Nullable matching requires null coverage, via `null` or an unguarded wildcard.
Null arms lower to searched `CASE ... WHEN tag IS NULL ...`. Arm-local IR
`PatternBinding` expressions retain declared payload types despite outer-join
null extension; they emit the underlying expression without a SQL cast. The
match's invariant check validates required active fields and inactive fields
before selecting any arm, including null and wildcard arms. Explicitly nullable
nested ADTs recursively permit the all-null missing representation.

### Flattened column naming and collisions

For a logical field named `PAYMENT`, La derives portable physical columns using
uppercase underscore names:

```text
PAYMENT_TAG
PAYMENT_CARD_LAST4
PAYMENT_BANK_TRANSFER_REFERENCE
```

The logical field name is followed by `_TAG`. Payload columns then add the
variant name and payload path. Nested ADTs recursively extend that path. Names
are generated in uppercase snake case, for example
`PAYMENT_BANK_TRANSFER_REFERENCE`.

Name resolution and collision rules:

- Compare physical names case-insensitively, matching common SQL catalog
  behavior.
- If two generated names collide, reject the schema with a compile-time error;
  never silently rename or overwrite a field.
- If a generated ADT column collides with another declared physical column,
  reject the schema. Users can avoid collisions by renaming the logical field.
- Each logical field owns a mapping to its physical column paths in the IR;
  SQL generation must use that mapping rather than recreate names ad hoc.

Flattening is La's canonical portable physical schema and is the default for
catalog validation and SQL backends.

### Native backend representations: catalog selection and strict opt-in

DuckDB may optimize the same logical type without changing La semantics. In
normal `run`/`compile` mode it selects a native representation only when the
catalog already has a compatible `STRUCT`; otherwise it keeps the portable
flattened plan. `--native-adts` makes the native representation mandatory and
fails if that schema is unavailable. This lets catalog compatibility drive an
optimization without silently changing or migrating stored data.

The backend verifies the catalog representation before rewriting the plan.
The strict `--native-adts` flag is useful in CI when a deployment is expected
to use native columns.

DuckDB's current native mapping uses a `STRUCT` with a `tag` field and one
nullable field for each flattened payload path. For `Payment`, a compatible
column resembles:

```sql
PAYMENT STRUCT(
    tag VARCHAR,
    card_last4 VARCHAR,
    card_billing_tag VARCHAR,
    card_billing_email_address VARCHAR,
    card_billing_phone_number VARCHAR,
    bank_transfer_reference VARCHAR
)
```

Tag members may use DuckDB `ENUM` in place of `VARCHAR`; the query compares
them against the declared La variant labels. The backend validates the named
members against catalog metadata before emitting field-path SQL.

The mapping direction is:

| Logical construct | Canonical portable form | DuckDB-native form |
| --- | --- | --- |
| Enum tag | `VARCHAR` discriminator | `ENUM('Pending', 'Completed', ...)` |
| Record payload | flattened nullable columns | `STRUCT(field TYPE, ...)` |
| Payload ADT | tag + flattened payload columns | `STRUCT(tag, variant_payload_paths...)` |
| Nested ADT | recursively flattened path | nested `STRUCT`/`ENUM` values |

SQL lowering operates on logical typed IR, while a backend-specific
physical-schema lowering pass maps logical fields to flattened columns or
native DuckDB paths. Representation choice is fixed for a given build/config
and checked against the catalog.

This separation is intentional: PostgreSQL and SQLite can follow the portable
mapping even if they do not expose the same native type features.

## Backend capabilities

A backend advertises capabilities separately from language semantics. For
example, DuckDB can eventually use `ENUM`, `STRUCT`, and `LIST`, while a more
limited backend may use the portable flattened form. A La module may later
request backend-specific capabilities explicitly; ordinary La code should not
depend on them.
