# La surface syntax (v0)

This document defines the implemented v0 surface syntax. The compiler's
internal representation is described in [ir.md](ir.md); supported and planned
language features are tracked in [status.md](status.md).

## v0 goal

Compile a simple `.la` file with declared schemas into DuckDB-executable SQL.

La declares schemas. DuckDB can be used to validate/test the compiled query against real data.

## ADT syntax

Enum-only ADTs, payload constructors (including nested constructors), and
payload patterns are implemented for flattened table schemas. Match binders
can be used inside expressions, including nested matches. See
[`examples/payload_adt.la`](../examples/payload_adt.la) for a runnable query.

`match` also supports guarded and wildcard arms:

```la
match payment {
    Card { last4 } if last4 == "1234" -> "known card",
    _ -> "other payment"
}
```

```la
type Payment =
    Card { last4: String }
    | BankTransfer { reference: String }

let payment = Card { last4 = "1234" }

match payment {
    Card { last4 } -> last4,
    BankTransfer { reference } -> reference
}
```

Rules:

- Variants may have zero payload fields (an enum case) or one named record
  payload.
- Constructor fields use `=`; pattern fields bind names without `=`.
- An unguarded variant arm counts toward exhaustiveness. Guards do not; use an
  unguarded `_` arm to cover remaining variants.
- An unguarded `_` arm must be last. Duplicate or unreachable arms are errors.
- Nested ADTs are allowed in payload fields and row schemas after their
  flattened schema mapping is implemented.

## v0 example

### La source

```la
type Customer = {
    CUSTOMER_ID: Int,
    NAME: String
}

type Sale = {
    SALE_ID: Int,
    CUSTOMER_ID: Int,
    AMOUNT: Decimal
}

let customers = table<Customer>("CUSTOMER")
let sales = table<Sale>("SALES")

customers
|> left_join(sales, (c, s) -> c.CUSTOMER_ID == s.CUSTOMER_ID)
|> group_by(c.CUSTOMER_ID)
|> aggregate {
    AVG_AMOUNT = avg(.AMOUNT)
}
```

### Expected SQL

```sql
SELECT
    c.CUSTOMER_ID,
    AVG(s.AMOUNT) AS AVG_AMOUNT
FROM CUSTOMER c
LEFT JOIN SALES s
    ON c.CUSTOMER_ID = s.CUSTOMER_ID
GROUP BY c.CUSTOMER_ID;
```

## Supported constructs

| Construct | Purpose | Example |
| --- | --- | --- |
| `type Name = { ... }` | Declare a row/schema type in La | `type Customer = { CUSTOMER_ID: Int, NAME: String }` |
| `type Name = A \| B` | Declare an enum-only ADT | `type Status = Pending \| Completed` |
| `type Name = A { ... } \| B { ... }` | Declare a payload ADT | `type Payment = Card { last4: String } \| Bank { reference: String }` |
| `match value { ... }` | Exhaustively branch on an enum | `match .STATUS { Pending -> "open", Completed -> "done" }` |
| `let name = ...` | Bind a relation/value to a name | `let customers = table<Customer>("CUSTOMER")` |
| `table<T>("NAME")` | Reference a database table with a declared La schema | `table<Customer>("CUSTOMER")` |
| `left_join(right, (l, r) -> ...)` | Left join with explicit left/right bindings | `left_join(sales, (c, s) -> c.CUSTOMER_ID == s.CUSTOMER_ID)` |
| `inner_join(right, (l, r) -> ...)` | Inner join with explicit bindings | `inner_join(sales, (c, s) -> c.CUSTOMER_ID == s.CUSTOMER_ID)` |
| `filter(pred)` / `where(pred)` | Filter rows by predicate | `filter(.AMOUNT > 10)` |
| `select(...)` / `project(...)` | Select/project columns | `select(.CUSTOMER_ID, .NAME)` or `select { A = .AMOUNT }` |
| `group_by(.COLUMN, ...)` | Group rows by key columns | `group_by(.CUSTOMER_ID)` |
| `aggregate { NAME = expr }` | Compute named aggregates over groups | `aggregate { AVG_AMOUNT = avg(.AMOUNT) }` |
| `order_by(...)` / `sort(...)` | Sort rows; supports `asc(...)`/`desc(...)` | `order_by(desc(.AMOUNT))` |
| `limit(n)` | Limit row count | `limit(10)` |
| `.COLUMN` | Unqualified column reference in pipeline context | `.AMOUNT` |
| `alias.COLUMN` | Qualified column reference | `c.CUSTOMER_ID` |
| Literals | Int, String, Bool | `1`, `"Alice"`, `true` |
| Binary ops | Comparison, logical, arithmetic | `.A == .B`, `.A > 1 and .B < 2`, `.A + 1` |
| `--` comments | Comment to the end of a line | `-- Load source data` |
| `/* ... */` comments | Non-nested block comment | `/* Load source data */` |

## Notes

- **ADT constructors.** Constructors validate payload field names and types.
  `match` supports ADT columns and constructed/computed ADT expressions,
  including nested payload bindings.
- **ADT matches.** Guards must be Boolean and arm result types must agree.
  DuckDB lowers matches to `CASE` and raises an execution error for invalid
  tags, missing active payloads, or populated inactive payloads.
- DuckDB uses native table `STRUCT` columns when the catalog already provides a
  compatible schema. `--native-adts` requires that layout instead of falling
  back to flattened columns. DuckDB `ENUM` tag members are accepted as well as
  `VARCHAR` members.
- Physical schema nullability, naming, and native-representation selection
  follow the design decisions in [lowering.md](lowering.md).
- **Schemas are declared in La**. The compiler uses these declarations for type checking and SQL generation.
- **DuckDB is the v0 validation target**. Compiled SQL should be executable by DuckDB against matching tables.
- **Deferred query execution**. Query pipelines compile to SQL and execute only at explicit run/materialization boundaries.
- **Ambiguity is explicit**. After joins, an unqualified column reference like `.CUSTOMER_ID` is rejected if both inputs provide that column; qualify it (for example, `c.CUSTOMER_ID`).
- **Comments**. Line comments begin with `//` and may appear wherever whitespace is allowed.
- **SQL emission is intentionally simple**. Some composed queries emit nested subqueries; correctness is prioritized over SQL prettiness for now.
- **Still deferred**. Row polymorphism, modules/imports, general user-defined
  functions, and non-DuckDB backends.
