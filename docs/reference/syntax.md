# Syntax and expression reference

This page documents the implemented surface grammar and expression behavior.
For type details see [types](types.md); for relational steps see
[operators](operators.md).

## Source files and top-level items

A `.la` file consists of declarations and query expressions. Current top-level
forms are:

```la
type Name = { FIELD: Type, ... }
type Alias = ExistingType
type Status = Pending | Complete
fn function_name(parameter: Type) -> Type = expression
let binding = relation_expression
relation_expression
```

Declarations are separated by whitespace/newlines; semicolons are not needed.

Supported comments are `-- line comment`, `// line comment`, and non-nested
`/* block comment */` where accepted by the parser/formatter. Source formatting
is checked by CLI validation.

## Name casing

Built-in operation names are lowercase and should be written exactly that way:
use `sum(...)`, `filter(...)`, `group_by(...)`, `order_by(...)`, `asc(...)`, and
`desc(...)`. Uppercase spellings such as `SUM` and `FILTER` are not aliases for
the built-ins.

User-declared names (function names, parameters, bindings, types, fields, and
ADT variants) currently resolve case-sensitively in La. DuckDB catalog matching
for physical table/column names is case-insensitive. Case-insensitive resolution
for user-declared names is a planned consistency improvement, not current
behavior.

## Type declarations

Record types declare row schemas:

```la
type Sale = {
    ID: Int,
    CUSTOMER_ID: Int,
    AMOUNT: Decimal
}
```

Aliases, enum-only ADTs, and payload ADTs are described in the
[type reference](types.md). `table<Type>("NAME")` associates a record schema
with a physical table.

## Expressions

### Literals

Supported scalar literals include integer (`42`), exact Decimal (`1.25`),
approximate Float (`1.25f` or `1f`), string (`"text"`), boolean (`true`, `false`),
and `null` (in null checks and ADT match patterns). Unary `-` forms negative numbers.
Exponent notation and leading-dot numeric literals are not supported. String
values are escaped when emitted to SQL. See [numeric behavior](types.md#numeric-behavior)
for precision, promotion, division, and overflow.

### Column access

```la
.AMOUNT
sale.AMOUNT
```

Unqualified fields are resolved in the current relation scope. Qualified fields
are used in join lambdas and row-qualified expressions.

### Operators and precedence

From lowest to highest precedence:

1. `or`
2. `and`
3. `not`
4. `==`, `!=`, `<`, `<=`, `>`, `>=`
5. binary `+`, `-`
6. `*`, `/`
7. unary `+`, `-`
8. calls, field access, parentheses

Operators are left-associative within their precedence level; comparisons accept
one comparison operator at a time. Arithmetic and boolean expressions are
lowered to corresponding SQL expressions. Comparisons with `null` using `==` or
`!=` become `IS NULL` / `IS NOT NULL`.

`not a == b` means `not (a == b)`, not `(not a) == b`. This changes the
prototype's former high-precedence `not` behavior; use explicit parentheses if
you intend to negate an operand. The supported unary operators are `not`
(Boolean), `+`, and `-` (numeric). All preserve operand nullability. Unary
operators associate to the right; chained comparisons are rejected.

### Conditional expressions

```la
if .HOME_SCORE > .AWAY_SCORE then .HOME_TEAM
else if .AWAY_SCORE > .HOME_SCORE then .AWAY_TEAM
else "Draw"
```

`if` lowers to SQL `CASE`. Branch expressions must have compatible result
types.

### Calls and functions

Built-in scalar calls include `coalesce(a, b, ...)` and `to_float(value)`;
aggregate calls include `avg`, `count`, `sum`, `min`, and `max`, with arities
documented under [operators](operators.md). User-defined
scalar functions have a single expression body:

```la
fn classify(amount: Decimal) -> String =
    if amount >= 1000 then "high" else "regular"
```

Function calls are expanded at compile time, not registered as SQL UDFs.
Nullable scalar parameters and return types use `?`, just like schema fields.
Nullable arguments cannot be passed to non-null parameters without handling
missing values (for example, with `coalesce`).
Constant recursion may be evaluated at compile time; recursive calls depending
on row data are rejected. `Function` parameters support statically supplied
named functions and lambdas; function values cannot be stored as runtime data.

### Pattern matching

```la
match payment {
    Card { last4 } if last4 == "1234" -> "known card",
    BankTransfer { reference } -> reference,
    _ -> "other"
}
```

Matches support ADTs, payload binders, guards, nested matches, constructors,
and wildcard arms. Each ADT variant needs an unguarded arm unless an unguarded
wildcard covers the remainder. Wildcard must be the last arm. Arm result types
must agree. DuckDB lowering validates malformed stored ADT layouts when a match
is evaluated.

Nullable ADT subjects additionally require null coverage: use `null -> value`
or an unguarded wildcard. `null if condition -> value` is allowed but does not
count as exhaustive. Variant payload binders retain their declared nullability,
not the nullability introduced by the enclosing ADT or left join. See
[nullable ADT matching](types.md#matching-nullable-adts).

## Query composition

Pipelines use `|>`:

```la
table<Sale>("SALES")
|> filter(.AMOUNT > 0)
|> group_by(.CUSTOMER_ID)
|> aggregate { TOTAL = sum(.AMOUNT) }
|> order_by(desc(.TOTAL))
```

Supported steps and detailed argument forms are listed in
[relational operators](operators.md). Query expressions compile to SQL; they do
not execute until `la run` or another explicit execution boundary.

## Type and business predicates

No type-level business predicate syntax is implemented yet. The intended
direction is for such a predicate to reuse ordinary La query expressions, not
introduce a separate constraint language. For example, `score <= 10` would be
written using the same comparison expression as a filter. Database `CHECK`
generation or validation at data boundaries is future work; a type declaration
currently does not enforce this predicate. See the
[type-constraint roadmap](../internal/plan.md#type-constraints-and-sql-enforcement-roadmap).

## Errors and limitations

The compiler reports syntax, name/schema, type/shape, and catalog errors before
execution where possible. Ambiguous unqualified fields, unknown columns,
unsupported scalar types, invalid function arities, and non-exhaustive matches
are rejected. For current implementation boundaries see [status](../internal/status.md).
