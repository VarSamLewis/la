# Syntax and expression reference

This page documents the implemented surface grammar and expression behavior.
For type details see [types](types.md); for relational steps see
[operators](operators.md).

## Source files and top-level items

A `.la` file consists of declarations, tests, and query expressions. Current top-level
forms are:

```la
type Name = { FIELD: Type, ... }
type Alias = ExistingType
type Status = Pending | Complete
fn function_name(parameter: Type) -> Type = expression
test "test name" { expect boolean_expression }
param external_value: Type
let binding = relation_expression
relation_expression
```

Declarations are separated by whitespace/newlines; semicolons are not needed.
Files containing tests do not need a top-level query expression. `test` and
`expect` are reserved keywords.

Supported comments are `-- line comment`, `// line comment`, and non-nested
`/* block comment */`, wherever whitespace is accepted. Formatting is independent
of syntax: parsing, compilation, execution, and the REPL accept valid source
regardless of indentation, tabs, trailing spaces, or a missing final newline.

### Formatting

Use `la fmt file.la` to format in place, or `la fmt --check file.la` for a
non-writing CI check. The formatter uses four spaces per multiline delimiter
nesting level, normalizes whitespace outside strings/comments, ensures a final
newline, and chooses canonical pipeline spellings. It preserves compact inline
layouts and existing line breaks (with at most one blank line), rather than
reflowing expressions to a line-width limit. String contents and comment text
are preserved. Formatting validates syntax but does not require a database or
successful semantic checking. Invalid syntax is never written back.

## Name casing

Built-in operation names are lowercase and should be written exactly that way:
use `sum(...)`, `filter(...)`, `group_by(...)`, `order_by(...)`, `asc(...)`, and
`desc(...)`. Uppercase spellings such as `SUM` and `FILTER` are not aliases for
the built-ins.

User-declared names (function names, parameters, bindings, types, fields, and
ADT variants) resolve case-sensitively in La by design. `customers` and
`Customers`, or `.Name` and `.name`, are different names. DuckDB catalog matching
for physical table/column names is case-insensitive, but that does not change
La name resolution. Names exposed together in one SQL schema/projection must
not collide ignoring case: `select { Name = .name, name = .name }` is rejected.
Join lambda aliases must likewise be distinct ignoring case. Distinct qualified
join inputs can each have an `id` column; use `left.id` and `right.id`.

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

## Example tests

```la
fn double(n: Int) -> Int = n * 2

test "double multiplies by two" {
    let input = 3
    expect double(input) == 6
    expect double(-2) == -4
}
```

Tests have unique, nonempty string names and contain only local `let` bindings
and `expect` expressions. At least one expectation is required. Expectations
must have non-nullable Bool type; only `true` passes. Local names cannot be
redeclared or shadow functions, and do not escape the test. Tests access functions
declared anywhere in the file, but not another test's locals or top-level relation
bindings. Assertions on database tables are not part of this syntax.

The initial test evaluator supports Int, Bool, and String literals and function
signatures, integer `+`, `-`, `*`, comparisons, Boolean operators, conditionals,
and user-defined scalar calls. Strings compare by UTF-8 lexical order; Bool
ordering places false before true. Binary operands are evaluated eagerly;
`if` evaluates only the selected branch. Integer arithmetic is checked at Int64
width. Recursive functions require a declared return type.

Division (which returns Float), Float/Decimal operations, NULLs and nullable
signatures, ADTs, built-in calls, higher-order functions, relation fixtures,
database access, and external parameters are not supported in test expressions.
Unsupported constructs are rejected even in untaken branches or transitively
called functions. Ordinary query capabilities are unchanged.

`parse`, `compile`, and `run` statically check test bodies but do not execute
them. Only [`la test`](cli.md#example-tests) runs expectations. It shares a
10,000-expression evaluation budget across each test's statements and permits
at most 64 nested function calls. Overflow and exhausted limits are execution
errors, distinct from failed expectations. These limits also protect compiler
constant evaluation. See [Write example tests](../how-to/write-example-tests.md).

## Expressions

### External parameters

Declare an external scalar with `param name: Type`, then use its name in scalar
expressions. A declaration specifies a type, not a value.

Parameter declarations are **top-level items**. They may appear anywhere in a
file, before or after the queries and functions that reference them, and are
available throughout that file. Put them near the top for readability. They
cannot be declared inside function bodies, lambdas, or pipeline expressions.

```la
param minimum_amount: Decimal
type Sale = { AMOUNT: Decimal }
table<Sale>("SALES")
|> filter(.AMOUNT >= minimum_amount)
```

Supply values at execution with [`--param`](cli.md#parameter-values), or with
the [REPL binding commands](../how-to/use-the-repl.md#bind-query-parameters).
Checking and SQL compilation do not require values. Parameters remain database
placeholders even when passed through inlined functions; they are never
compile-time constants. Function/lambda parameters and pattern bindings shadow
external parameters lexically. Duplicate value declarations, including collisions
with functions, relation bindings, and ADT variants, are rejected.

Parameters cannot replace identifiers, schema names, table names, operators,
function names, or SQL fragments. `limit` still requires a constant integer.
Defaults and composite bindings are not supported. See
[parameter types](types.md#parameter-types) for Decimal precision and nullability.

### Literals

Supported scalar literals include integer (`42`), exact Decimal (`1.25`),
approximate Float (`1.25f` or `1f`), string (`"text"`), boolean (`true`, `false`),
and `null` (in null checks and ADT match patterns). Unary `-` forms negative numbers.
Exponent notation and leading-dot numeric literals are not supported. String
values are escaped when emitted to SQL. See [numeric behavior](types.md#numeric-behavior)
for precision, promotion, division, and overflow.

### Strings

Strings use double quotes only. Literal Unicode is accepted. Supported escapes:

| Source | Value |
| --- | --- |
| `\"` | Double quote |
| `\\` | Backslash |
| `\n` | Newline |
| `\r` | Carriage return |
| `\t` | Tab |
| `\u{1F600}` | Unicode scalar value, here 😀 (1–6 hex digits) |

```la
"She said \"hello\"."
"C:\\data\\sales.csv"
"first line\nsecond line"
"Unicode: \u{1F600} 😀"
```

Unknown escapes, invalid Unicode scalar values (including surrogates), and raw
newlines inside strings are syntax errors. Use `\n`/`\r` for line breaks.
Single quotes are ordinary characters inside double-quoted strings, not source
string delimiters. SQL quoting is a separate compiler responsibility.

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

Function calls are expanded into the caller's query. See
[function parameter/result types](types.md#function-parameter-and-result-types)
for `Function`, `Table<Row>`, structural inputs, and nullable signature contracts.
Recursive functions require an explicit result annotation. Constant recursion
may be evaluated at compile time; recursive calls depending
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

There is no type-level business predicate syntax. Write business predicates as
ordinary query expressions, such as `filter(.score <= 10)`. Deferred refinements
and data-enforcement designs are listed in the [roadmap](../explanation/roadmap.md).

## Errors and limitations

The compiler reports syntax, name/schema, type/shape, and catalog errors before
execution where possible. Ambiguous unqualified fields, unknown columns,
unsupported scalar types, invalid function arities, and non-exhaustive matches
are rejected. For current boundaries see [overview and scope](../explanation/overview.md).

## Glossary

| Term | Meaning in La |
| --- | --- |
| AST | Abstract syntax tree: parsed declarations and expressions, before type/shape lowering. |
| Lowering | Translating a high-level representation into a more explicit one, such as source into a typed query plan or arithmetic into checked operations. |
| IR | Intermediate representation: the typed relational plan between parsing and SQL emission. |
| Logical schema | Query-visible field names, types, and nullability, independent of storage layout. |
| Physical schema | Actual database columns/types, including ADT storage layout. |
| Catalog | Metadata about existing tables/columns/types; reading it is not a scan of all stored values. |
| Backend/adapter | Integration that checks an engine's capabilities, emits compatible SQL, and handles database access. Only DuckDB is implemented today. |
| Semantic contract | An observable guarantee, such as checked overflow or NULL ordering, that an adapter must preserve or reject with a reason. |
| ADT | Algebraic data type: a closed choice among variants, optionally with named payloads. |
| Tag/discriminator | The value identifying an ADT's selected variant, separate from its payload. |
| Flattened/portable representation | ADT storage using a tag and separate variant/payload columns. "Portable" describes the layout, not support for every engine. |
| Native representation | A backend-specific layout, currently compatible DuckDB STRUCT columns, preserving the logical ADT semantics. |
| Inlining/specialization | Expanding a function/lambda into its caller at compilation, rather than storing runtime function values or installing SQL UDFs. |
| Deferred query | A binding/function result describing a plan; naming it does not execute or materialize it. |
| Null extension | A left join's NULL right-side values for unmatched left rows. |
| Execution/materialization boundary | A point at which a plan is executed and results obtained, such as `run` or a REPL query. |
